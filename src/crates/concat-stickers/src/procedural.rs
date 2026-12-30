// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Concat contributors

//! Offline procedural sticker animation engine (all 27 requested presets) with
//! bilinear sprite warping, procedural particle/glitch/lightning layers, and
//! export to PNG, GIF, Animated WebP, APNG, ProRes 4444 alpha MOV, and WebM alpha.

use std::f64::consts::TAU;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};

/// Procedural animation presets: 27 core presets plus 7 character animations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProceduralPreset {
    Bounce,
    Pop,
    Shake,
    Wiggle,
    Spin,
    Float,
    Pulse,
    Blink,
    Stretch,
    Squash,
    Swing,
    Jump,
    ElasticBounce,
    Breathing,
    Heartbeat,
    GlowPulse,
    NeonFlicker,
    Glitch,
    ZoomInOut,
    Explosion,
    Confetti,
    FireParticles,
    Lightning,
    Sparkles,
    LiquidMotion,
    MagneticMovement,
    Rotation3D,
    AuraPowerup,
    RubberStretch,
    SpinDash,
    HugWiggle,
    SlapstickBoing,
    NinjaDash,
    VictoryDance,
    HeartHop,
    DizzyStars,
    PanicDash,
    ComicBoom,
}

impl ProceduralPreset {
    pub const ALL: [ProceduralPreset; 38] = [
        ProceduralPreset::Bounce,
        ProceduralPreset::Pop,
        ProceduralPreset::Shake,
        ProceduralPreset::Wiggle,
        ProceduralPreset::Spin,
        ProceduralPreset::Float,
        ProceduralPreset::Pulse,
        ProceduralPreset::Blink,
        ProceduralPreset::Stretch,
        ProceduralPreset::Squash,
        ProceduralPreset::Swing,
        ProceduralPreset::Jump,
        ProceduralPreset::ElasticBounce,
        ProceduralPreset::Breathing,
        ProceduralPreset::Heartbeat,
        ProceduralPreset::GlowPulse,
        ProceduralPreset::NeonFlicker,
        ProceduralPreset::Glitch,
        ProceduralPreset::ZoomInOut,
        ProceduralPreset::Explosion,
        ProceduralPreset::Confetti,
        ProceduralPreset::FireParticles,
        ProceduralPreset::Lightning,
        ProceduralPreset::Sparkles,
        ProceduralPreset::LiquidMotion,
        ProceduralPreset::MagneticMovement,
        ProceduralPreset::Rotation3D,
        ProceduralPreset::AuraPowerup,
        ProceduralPreset::RubberStretch,
        ProceduralPreset::SpinDash,
        ProceduralPreset::HugWiggle,
        ProceduralPreset::SlapstickBoing,
        ProceduralPreset::NinjaDash,
        ProceduralPreset::VictoryDance,
        ProceduralPreset::HeartHop,
        ProceduralPreset::DizzyStars,
        ProceduralPreset::PanicDash,
        ProceduralPreset::ComicBoom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bounce => "Bounce",
            Self::Pop => "Pop",
            Self::Shake => "Shake",
            Self::Wiggle => "Wiggle",
            Self::Spin => "Spin",
            Self::Float => "Float",
            Self::Pulse => "Pulse",
            Self::Blink => "Blink",
            Self::Stretch => "Stretch",
            Self::Squash => "Squash",
            Self::Swing => "Swing",
            Self::Jump => "Jump",
            Self::ElasticBounce => "Elastic bounce",
            Self::Breathing => "Breathing",
            Self::Heartbeat => "Heartbeat",
            Self::GlowPulse => "Glow pulse",
            Self::NeonFlicker => "Neon flicker",
            Self::Glitch => "Glitch",
            Self::ZoomInOut => "Zoom in and out",
            Self::Explosion => "Explosion",
            Self::Confetti => "Confetti",
            Self::FireParticles => "Fire particles",
            Self::Lightning => "Lightning",
            Self::Sparkles => "Sparkles",
            Self::LiquidMotion => "Liquid motion",
            Self::MagneticMovement => "Magnetic movement",
            Self::Rotation3D => "3D rotation",
            Self::AuraPowerup => "Character: Aura Powerup",
            Self::RubberStretch => "Character: Rubber Stretch",
            Self::SpinDash => "Character: Spin Dash",
            Self::HugWiggle => "Character: Hug Wiggle",
            Self::SlapstickBoing => "Character: Slapstick Boing",
            Self::NinjaDash => "Character: Ninja Dash",
            Self::VictoryDance => "Character: Victory Dance",
            Self::HeartHop => "Cartoon: Heart Hop",
            Self::DizzyStars => "Cartoon: Dizzy Stars",
            Self::PanicDash => "Cartoon: Panic Dash",
            Self::ComicBoom => "Cartoon: Comic Boom",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlaybackMode {
    SeamlessLoop,
    Reverse,
    PingPong,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportFormat {
    Png,
    Gif,
    AnimatedWebp,
    Apng,
    ProResAlphaMov,
    WebmAlpha,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Gif => "gif",
            Self::AnimatedWebp => "webp",
            Self::Apng => "apng",
            Self::ProResAlphaMov => "mov",
            Self::WebmAlpha => "webm",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProceduralSpec {
    pub preset: ProceduralPreset,
    pub duration: f64,
    pub intensity: f64,
    pub fps: u32,
    pub playback: PlaybackMode,
    pub transparent: bool,
    pub size: u32,
}

impl Default for ProceduralSpec {
    fn default() -> Self {
        Self {
            preset: ProceduralPreset::Bounce,
            duration: 2.0,
            intensity: 1.0,
            fps: 24,
            playback: PlaybackMode::SeamlessLoop,
            transparent: true,
            size: 512,
        }
    }
}

#[derive(Clone, Copy)]
struct FrameTransform {
    dx: f64,
    dy: f64,
    sx: f64,
    sy: f64,
    rot_rad: f64,
    opacity: f64,
    glow: f64,
    glitch: f64,
    liquid: f64,
}

fn eval_transform(preset: ProceduralPreset, p: f64, amp: f64) -> FrameTransform {
    let t = p * TAU;
    let mut ft = FrameTransform {
        dx: 0.0,
        dy: 0.0,
        sx: 1.0,
        sy: 1.0,
        rot_rad: 0.0,
        opacity: 1.0,
        glow: 0.0,
        glitch: 0.0,
        liquid: 0.0,
    };
    match preset {
        ProceduralPreset::Bounce => {
            ft.dy = -0.10 * amp * (t.sin().abs());
            ft.sx = 1.0 + 0.05 * amp * (1.0 - t.sin().abs());
            ft.sy = 1.0 - 0.04 * amp * (1.0 - t.sin().abs());
        }
        ProceduralPreset::Pop => {
            let s = (1.0 - (-8.0 * p).exp() * (14.0 * p).cos()) * (1.0 - (p * 0.25).powi(4));
            let k = 0.65 + 0.35 * s;
            ft.sx = k;
            ft.sy = k;
        }
        ProceduralPreset::Shake => {
            ft.dx = 0.03 * amp * (t * 6.0).sin();
            ft.dy = 0.015 * amp * (t * 7.0).cos();
        }
        ProceduralPreset::Wiggle => {
            ft.rot_rad = (12.0 * amp * (t * 2.0).sin()).to_radians();
        }
        ProceduralPreset::Spin => {
            ft.rot_rad = t * amp.max(0.25).round();
        }
        ProceduralPreset::Float => {
            ft.dy = -0.04 * amp * t.sin();
            ft.rot_rad = (2.5 * amp * t.cos()).to_radians();
        }
        ProceduralPreset::Pulse => {
            let k = 1.0 + 0.09 * amp * (0.5 - 0.5 * t.cos());
            ft.sx = k;
            ft.sy = k;
        }
        ProceduralPreset::Blink => {
            ft.opacity = if (t * 2.0).sin() >= 0.0 { 1.0 } else { (1.0 - 0.8 * amp).clamp(0.1, 1.0) };
        }
        ProceduralPreset::Stretch => {
            ft.sx = 1.0 + 0.16 * amp * t.sin();
            ft.sy = 1.0 - 0.12 * amp * t.sin();
        }
        ProceduralPreset::Squash => {
            let sq = t.sin().abs();
            ft.sx = 1.0 + 0.22 * amp * (1.0 - sq);
            ft.sy = 1.0 - 0.18 * amp * (1.0 - sq);
        }
        ProceduralPreset::Swing => {
            ft.rot_rad = (18.0 * amp * t.sin()).to_radians();
            ft.dx = 0.03 * amp * t.sin();
        }
        ProceduralPreset::Jump => {
            let y = (t.sin()).max(0.0);
            ft.dy = -0.16 * amp * y;
            ft.sy = 1.0 + 0.12 * amp * y;
            ft.sx = 1.0 - 0.06 * amp * y;
        }
        ProceduralPreset::ElasticBounce => {
            let decay = (-4.0 * p).exp();
            let s = 1.0 + 0.25 * amp * decay * (p * 18.0).sin();
            ft.sx = s;
            ft.sy = 2.0 - s;
        }
        ProceduralPreset::Breathing => {
            let b = 0.5 - 0.5 * t.cos();
            let k = 1.0 + 0.06 * amp * b;
            ft.sx = k;
            ft.sy = k;
            ft.opacity = (1.0 - 0.2 * amp * (1.0 - b)).clamp(0.3, 1.0);
        }
        ProceduralPreset::Heartbeat => {
            let b = (-((p - 0.15) / 0.06).powi(2)).exp() + 0.75 * (-((p - 0.34) / 0.06).powi(2)).exp();
            let k = 1.0 + 0.16 * amp * b;
            ft.sx = k;
            ft.sy = k;
        }
        ProceduralPreset::GlowPulse => {
            ft.glow = (0.5 - 0.5 * t.cos()) * amp;
            let k = 1.0 + 0.04 * amp * (0.5 - 0.5 * t.cos());
            ft.sx = k;
            ft.sy = k;
        }
        ProceduralPreset::NeonFlicker => {
            let h = ((p * 23.0).sin() * 43758.5).fract().abs();
            let dip = if h > 0.72 { 0.35 } else { 1.0 };
            ft.opacity = (dip * 0.85_f64 + 0.15_f64).min(1.0);
            ft.glow = amp * dip;
        }
        ProceduralPreset::Glitch => {
            ft.glitch = amp;
            let step = (p * 16.0).floor();
            ft.dx = if (step as i32) % 4 == 1 { 0.025 * amp } else { 0.0 };
        }
        ProceduralPreset::ZoomInOut => {
            let k = 0.85 + 0.28 * amp * (0.5 - 0.5 * t.cos());
            ft.sx = k;
            ft.sy = k;
        }
        ProceduralPreset::Explosion => {
            let k = 0.88 + 0.18 * amp * (1.0 - (-6.0 * p).exp());
            ft.sx = k;
            ft.sy = k;
        }
        ProceduralPreset::Confetti | ProceduralPreset::FireParticles | ProceduralPreset::Sparkles | ProceduralPreset::Lightning => {
            let k = 1.0 + 0.03 * amp * t.sin();
            ft.sx = k;
            ft.sy = k;
        }
        ProceduralPreset::LiquidMotion => {
            ft.liquid = amp;
            ft.sx = 1.0 + 0.06 * amp * t.sin();
            ft.sy = 1.0 + 0.06 * amp * (t + 1.5).sin();
        }
        ProceduralPreset::MagneticMovement => {
            ft.dx = 0.045 * amp * t.cos();
            ft.dy = 0.03 * amp * (t * 2.0).sin();
        }
        ProceduralPreset::Rotation3D => {
            ft.sx = (t.cos().abs()).max(0.18);
            ft.dy = -0.02 * amp * t.sin();
        }
        ProceduralPreset::AuraPowerup => {
            ft.dx = 0.018 * amp * (t * 11.0).sin();
            ft.dy = -0.035 * amp * (0.5 + 0.5 * (t * 2.0).sin());
            let k = 1.0 + 0.1 * amp * (0.5 - 0.5 * (t * 3.0).cos());
            ft.sx = k;
            ft.sy = k;
            ft.glow = 0.9 * amp * (0.4 + 0.6 * (t * 3.0).sin().abs());
        }
        ProceduralPreset::RubberStretch => {
            let whip = (p * TAU * 2.0).sin();
            ft.sx = (1.0 + 0.34 * amp * whip).max(0.55);
            ft.sy = (1.0 - 0.22 * amp * whip).max(0.55);
            ft.dx = 0.07 * amp * whip;
        }
        ProceduralPreset::SpinDash => {
            ft.rot_rad = t * 3.0 * amp.max(0.5).round();
            ft.dx = 0.09 * amp * (t * 1.5).sin();
            let sq = 0.88 + 0.12 * t.cos().abs();
            ft.sx = sq;
            ft.sy = sq;
            ft.glow = 0.45 * amp;
        }
        ProceduralPreset::HugWiggle => {
            ft.rot_rad = (16.0 * amp * (t * 2.0).sin()).to_radians();
            let loom = 0.96 + 0.14 * amp * (0.5 - 0.5 * t.cos());
            ft.sx = loom;
            ft.sy = loom;
            ft.dy = -0.025 * amp * (t * 2.0).cos().abs();
        }
        ProceduralPreset::SlapstickBoing => {
            let hop = t.sin().abs();
            ft.dy = -0.15 * amp * hop;
            ft.sx = 1.0 + 0.24 * amp * (1.0 - hop);
            ft.sy = 1.0 - 0.18 * amp * (1.0 - hop);
            ft.rot_rad = (9.0 * amp * t.cos()).to_radians();
        }
        ProceduralPreset::NinjaDash => {
            let dash = (p * TAU).sin();
            ft.dx = 0.14 * amp * dash;
            ft.rot_rad = (-10.0 * amp * dash).to_radians();
            ft.sx = 1.0 + 0.12 * amp * dash.abs();
            ft.sy = 1.0 - 0.06 * amp * dash.abs();
        }
        ProceduralPreset::HeartHop => {
            let a = amp.min(1.4);
            let hop = (0.5 - 0.5 * t.cos()).powi(2);
            let squash = (t.cos().max(0.0)).powi(6);
            ft.sx = 1.0 + a * (0.15 * squash - 0.06 * hop);
            ft.sy = 1.0 - a * 0.15 * squash;
            ft.dy = (1.0 - ft.sy) * 0.36 - a * 0.088 * hop;
            ft.rot_rad = 0.09 * a * t.sin();
        }
        ProceduralPreset::DizzyStars => {
            ft.rot_rad = 0.19 * amp.min(1.5) * t.sin();
            ft.dx = 0.038 * amp.min(1.5) * t.cos();
            ft.dy = 0.065 + 0.02 * (2.0 * t).sin();
            ft.sx = 0.92;
            ft.sy = 0.92;
        }
        ProceduralPreset::PanicDash => {
            let a = amp.min(1.6);
            ft.dx = 0.055 * a * t.sin();
            ft.dy = -0.044 * a * (3.0 * t).sin().abs();
            ft.rot_rad = a * (0.085 * (6.0 * t).sin() - 0.08 * t.cos());
            ft.sx = 0.91 + 0.05 * a * (6.0 * t).cos();
            ft.sy = 0.94 - 0.05 * a * (6.0 * t).cos();
        }
        ProceduralPreset::ComicBoom => {
            let kick = (t - 1.55).cos().max(0.0).powi(12);
            let windup = (t - 0.78).cos().max(0.0).powi(12);
            ft.sx = 0.93 + amp.min(1.5) * (0.18 * kick + 0.04 * windup);
            ft.sy = 0.93 + amp.min(1.5) * (0.18 * kick - 0.15 * windup);
            ft.dy = 0.36 * (ft.sx - ft.sy);
            ft.rot_rad = 0.11 * amp.min(1.5) * kick * (8.0 * t).sin();
        }
        ProceduralPreset::VictoryDance => {
            let step = (p * TAU * 2.0).sin();
            ft.dy = -0.08 * amp * step.abs();
            ft.dx = 0.04 * amp * (p * TAU).sin();
            ft.rot_rad = (10.0 * amp * (p * TAU).cos()).to_radians();
            let k = 1.0 + 0.06 * amp * step.abs();
            ft.sx = k;
            ft.sy = k;
        }
    }
    ft
}

/// Renders `source` (`DynamicImage`) into `n` RGBA frames for `spec`.
pub fn render_frames(
    source: &DynamicImage,
    spec: &ProceduralSpec,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
) -> Result<Vec<RgbaImage>, String> {
    let size = spec.size.clamp(64, 2048);
    let fps = spec.fps.clamp(6, 60);
    let n_frames = ((spec.duration.max(0.25) * f64::from(fps)).round() as u32).max(2);

    // Pre-scale source cleanly inside 72% of canvas so motions/particles have generous margin.
    let (sw, sh) = source.dimensions();
    let max_inner = (size as f32 * 0.72).round().max(16.0);
    let scale = (max_inner / sw.max(1) as f32).min(max_inner / sh.max(1) as f32);
    let tw = ((sw as f32 * scale).round() as u32).max(1);
    let th = ((sh as f32 * scale).round() as u32).max(1);
    let sprite = source
        .resize_exact(tw, th, image::imageops::FilterType::Lanczos3)
        .to_rgba8();

    let mut frames = Vec::with_capacity(n_frames as usize);
    for idx in 0..n_frames {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".to_owned());
        }
        let raw_p = f64::from(idx) / f64::from(n_frames);
        let p = match spec.playback {
            PlaybackMode::SeamlessLoop => raw_p,
            PlaybackMode::Reverse => 1.0 - raw_p,
            PlaybackMode::PingPong => {
                if raw_p < 0.5 {
                    raw_p * 2.0
                } else {
                    (1.0 - raw_p) * 2.0
                }
            }
        };
        let ft = eval_transform(spec.preset, p, spec.intensity.clamp(0.1, 3.0));
        let mut canvas = if spec.transparent {
            RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]))
        } else {
            RgbaImage::from_pixel(size, size, Rgba([18, 18, 22, 255]))
        };

        draw_warped_sprite(&mut canvas, &sprite, &ft, p);
        draw_particles(&mut canvas, spec.preset, p, spec.intensity);
        frames.push(canvas);
        progress(f32::from(idx as u16 + 1) / f32::from(n_frames as u16));
    }
    Ok(frames)
}

fn draw_warped_sprite(canvas: &mut RgbaImage, sprite: &RgbaImage, ft: &FrameTransform, p: f64) {
    let cw = canvas.width() as f64;
    let ch = canvas.height() as f64;
    let sw = sprite.width() as f64;
    let sh = sprite.height() as f64;
    let cx = cw * (0.5 + ft.dx);
    let cy = ch * (0.5 + ft.dy);
    let cos_r = ft.rot_rad.cos();
    let sin_r = ft.rot_rad.sin();
    let inv_sx = 1.0 / ft.sx.max(0.05);
    let inv_sy = 1.0 / ft.sy.max(0.05);

    for y in 0..canvas.height() {
        let wy = f64::from(y) - cy;
        let wave_x = if ft.liquid > 0.0 {
            (f64::from(y) * 0.08 + p * TAU * 2.0).sin() * 5.0 * ft.liquid
        } else {
            0.0
        };
        let glitch_shift = if ft.glitch > 0.0 && ((y / 14 + (p * 12.0) as u32) % 7 == 0) {
            8.0 * ft.glitch
        } else {
            0.0
        };
        for x in 0..canvas.width() {
            let wx = f64::from(x) - cx + wave_x + glitch_shift;
            let lx = (wx * cos_r + wy * sin_r) * inv_sx + sw * 0.5;
            let ly = (-wx * sin_r + wy * cos_r) * inv_sy + sh * 0.5;
            if lx >= 0.0 && ly >= 0.0 && lx < sw - 1.0 && ly < sh - 1.0 {
                let x0 = lx as u32;
                let y0 = ly as u32;
                let fx = (lx - f64::from(x0)) as f32;
                let fy = (ly - f64::from(y0)) as f32;
                let p00 = sprite.get_pixel(x0, y0).0;
                let p10 = sprite.get_pixel(x0 + 1, y0).0;
                let p01 = sprite.get_pixel(x0, y0 + 1).0;
                let p11 = sprite.get_pixel(x0 + 1, y0 + 1).0;
                let mut rgba = [0u8; 4];
                for c in 0..4 {
                    let top = f32::from(p00[c]) * (1.0 - fx) + f32::from(p10[c]) * fx;
                    let bot = f32::from(p01[c]) * (1.0 - fx) + f32::from(p11[c]) * fx;
                    let v = top * (1.0 - fy) + bot * fy;
                    rgba[c] = v.round().clamp(0.0, 255.0) as u8;
                }
                if ft.glow > 0.0 && rgba[3] > 20 {
                    let boost = (ft.glow * 48.0) as u16;
                    rgba[0] = (u16::from(rgba[0]) + boost).min(255) as u8;
                    rgba[1] = (u16::from(rgba[1]) + boost / 2).min(255) as u8;
                    rgba[2] = (u16::from(rgba[2]) + boost / 2).min(255) as u8;
                }
                rgba[3] = (f64::from(rgba[3]) * ft.opacity).round().clamp(0.0, 255.0) as u8;
                if rgba[3] > 0 {
                    blend_pixel(canvas.get_pixel_mut(x, y), Rgba(rgba));
                }
            }
        }
    }
}

fn blend_pixel(dst: &mut Rgba<u8>, src: Rgba<u8>) {
    let sa = f32::from(src[3]) / 255.0;
    let da = f32::from(dst[3]) / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-6 {
        return;
    }
    for c in 0..3 {
        let num = f32::from(src[c]) * sa + f32::from(dst[c]) * da * (1.0 - sa);
        dst[c] = (num / out_a).round().clamp(0.0, 255.0) as u8;
    }
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

fn draw_disc(img: &mut RgbaImage, cx: i32, cy: i32, r: i32, col: Rgba<u8>) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    for dy in -r..=r {
        for dx in -r..=r {
            if dx * dx + dy * dy <= r * r {
                let x = cx + dx;
                let y = cy + dy;
                if x >= 0 && y >= 0 && x < w && y < h {
                    blend_pixel(img.get_pixel_mut(x as u32, y as u32), col);
                }
            }
        }
    }
}

fn draw_particles(img: &mut RgbaImage, preset: ProceduralPreset, p: f64, amp: f64) {
    let size = img.width() as f64;
    let r_base = (size * 0.015 * amp.clamp(0.4, 2.0)).round() as i32;
    match preset {
        ProceduralPreset::HeartHop | ProceduralPreset::DizzyStars
        | ProceduralPreset::PanicDash | ProceduralPreset::ComicBoom => {
            use ProceduralPreset::*;
            let count = match preset { ComicBoom => 14, DizzyStars => 5, _ => 6 };
            for i in 0..count {
                let angle = TAU * i as f64 / count as f64;
                let u = (p + i as f64 / count as f64).fract();
                let side = if i % 2 == 0 { -1.0 } else { 1.0 };
                let pulse = (u * TAU * 0.5).sin();
                let (x,y,r,color) = match preset {
                    HeartHop => (0.5 + side * (0.38 + 0.04 * (TAU*u).sin()), 0.7 - 0.62*u,
                        0.057*pulse, [255,54,110,255]),
                    DizzyStars => (0.5 + 0.34*(TAU*u).cos(), 0.11 + 0.05*(TAU*u).sin(),
                        0.039 + 0.012*(TAU*u).sin(), [255,211,34,255]),
                    PanicDash => (0.5 + side*(0.32 + 0.12*u), 0.23 + 0.32*u*u,
                        0.037*pulse, [43,196,255,255]),
                    _ => {
                        let k = ((p-0.16)/0.36).clamp(0.0,1.0);
                        let dist = 0.34 + 0.125*k;
                        (0.5+dist*angle.cos(),0.5+dist*angle.sin(),
                            0.057*(k*TAU*0.5).sin(), if i%2==0 {[255,216,27,255]} else {[255,91,34,255]})
                    }
                };
                let radius = r * size * amp.clamp(0.6,1.25);
                if radius < 0.75 { continue; }
                let span = radius.ceil() as i32;
                for j in -span..=span {
                    for k in -span..=span {
                        let a = k as f64 / radius;
                        let b = j as f64 / radius;
                        let inside = match preset {
                            HeartHop => {
                                let h = -b*1.35 + 0.15;
                                let w = (a*1.25).powi(2);
                                (w+h*h-1.0).powi(3) <= w*h.powi(3)
                            }
                            DizzyStars => a.hypot(b) < 0.64 + 0.34*(5.0*b.atan2(a)+TAU*p).cos(),
                            PanicDash => a*a+(b-0.26).powi(2)<0.36 || (b<0.0 && a.abs()<0.55*(b+1.0)),
                            _ => (a*angle.cos()+b*angle.sin()).abs()
                                + 4.0*(b*angle.cos()-a*angle.sin()).abs() < 1.0,
                        };
                        let px = (x*size) as i32+k;
                        let py = (y*size) as i32+j;
                        if inside && px>=0 && py>=0 && px<img.width() as i32 && py<img.height() as i32 {
                            blend_pixel(img.get_pixel_mut(px as u32,py as u32), Rgba(color));
                        }
                    }
                }
            }
        }
        ProceduralPreset::Explosion => {
            for i in 0..16 {
                let ang = f64::from(i) * TAU / 16.0;
                let dist = size * 0.42 * p;
                let cx = (size * 0.5 + ang.cos() * dist) as i32;
                let cy = (size * 0.5 + ang.sin() * dist) as i32;
                let alpha = ((1.0 - p) * 240.0).clamp(0.0, 255.0) as u8;
                let col = if i % 2 == 0 {
                    Rgba([249, 115, 22, alpha])
                } else {
                    Rgba([225, 29, 72, alpha])
                };
                draw_disc(img, cx, cy, (r_base + 3).max(2), col);
            }
        }
        ProceduralPreset::Confetti => {
            let cols = [
                Rgba([225, 29, 72, 235]),
                Rgba([250, 204, 21, 235]),
                Rgba([37, 99, 235, 235]),
                Rgba([34, 197, 94, 235]),
            ];
            for i in 0..18usize {
                let fi = i as f64;
                let fx = ((fi * 0.37) % 1.0) * size;
                let fy = (((fi * 0.19) + p) % 1.0) * size;
                draw_disc(img, fx as i32, fy as i32, r_base.max(3), cols[i % cols.len()]);
            }
        }
        ProceduralPreset::FireParticles => {
            for i in 0..14 {
                let phase = (p + f64::from(i) / 14.0) % 1.0;
                let fx = size * 0.5 + ((f64::from(i) * 2.1 + p * TAU).sin() * size * 0.22);
                let fy = size * (0.85 - phase * 0.72);
                let alpha = ((1.0 - phase) * 220.0) as u8;
                draw_disc(img, fx as i32, fy as i32, r_base.max(3), Rgba([251, 146, 60, alpha]));
            }
        }
        ProceduralPreset::Sparkles => {
            for i in 0..12 {
                let ang = f64::from(i) * TAU / 12.0 + p * 1.2;
                let rad = size * (0.28 + 0.14 * ((p * TAU + f64::from(i)).sin()));
                let cx = (size * 0.5 + ang.cos() * rad) as i32;
                let cy = (size * 0.5 + ang.sin() * rad) as i32;
                let a = ((0.5 + 0.5 * (p * TAU * 2.0 + f64::from(i)).sin()) * 255.0) as u8;
                draw_disc(img, cx, cy, r_base.max(2), Rgba([255, 240, 150, a]));
            }
        }
        ProceduralPreset::Lightning => {
            if (p * 8.0).fract() < 0.45 {
                let pts = [(0.2, 0.1), (0.45, 0.38), (0.32, 0.52), (0.72, 0.88)];
                for w in pts.windows(2) {
                    for s in 0..16 {
                        let u = f64::from(s) / 15.0;
                        let x = (w[0].0 + (w[1].0 - w[0].0) * u) * size;
                        let y = (w[0].1 + (w[1].1 - w[0].1) * u) * size;
                        draw_disc(img, x as i32, y as i32, 3, Rgba([56, 189, 248, 220]));
                    }
                }
            }
        }
        ProceduralPreset::AuraPowerup => {
            for i in 0..18 {
                let phase = (p * 1.5 + f64::from(i) / 18.0) % 1.0;
                let ang = f64::from(i) * TAU / 18.0;
                let rx = size * (0.28 + 0.18 * phase) * ang.cos();
                let ry = size * (0.88 - phase * 0.78);
                let cx = (size * 0.5 + rx * 0.75) as i32;
                let alpha = ((1.0 - phase) * 235.0) as u8;
                let col = if i % 2 == 0 {
                    Rgba([250, 204, 21, alpha])
                } else {
                    Rgba([56, 189, 248, alpha])
                };
                draw_disc(img, cx, ry as i32, (r_base + 2).max(3), col);
            }
        }
        ProceduralPreset::SpinDash | ProceduralPreset::NinjaDash => {
            let col = if preset == ProceduralPreset::SpinDash {
                Rgba([56, 189, 248, 210])
            } else {
                Rgba([239, 68, 68, 200])
            };
            for row in 0..5 {
                let y = (size * (0.22 + f64::from(row) * 0.14)) as i32;
                for s in 0..12 {
                    let x = (((f64::from(s) / 12.0 + p * 2.0 + f64::from(row) * 0.13) % 1.0) * size) as i32;
                    draw_disc(img, x, y, 2, col);
                }
            }
        }
        ProceduralPreset::SlapstickBoing | ProceduralPreset::VictoryDance => {
            let cols = [
                Rgba([250, 204, 21, 235]),
                Rgba([225, 29, 72, 235]),
                Rgba([56, 189, 248, 235]),
            ];
            for i in 0..8usize {
                let ang = (i as f64) * TAU / 8.0 + p * TAU;
                let rad = size * 0.39;
                let cx = (size * 0.5 + ang.cos() * rad) as i32;
                let cy = (size * 0.5 + ang.sin() * rad) as i32;
                draw_disc(img, cx, cy, r_base.max(3), cols[i % cols.len()]);
            }
        }
        _ => {}
    }
}

/// Exports rendered frames as PNG, GIF, Animated WebP, APNG, ProRes 4444 MOV, or WebM Alpha.
pub fn export_frames(
    frames: &[RgbaImage],
    fps: u32,
    format: ExportFormat,
    dest: &Path,
) -> Result<(), String> {
    let first = frames.first().ok_or_else(|| "no frames to export".to_owned())?;
    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match format {
        ExportFormat::Png => first
            .save_with_format(dest, image::ImageFormat::Png)
            .map_err(|e| e.to_string()),
        ExportFormat::Gif => {
            let file = std::fs::File::create(dest).map_err(|e| e.to_string())?;
            let (w, h) = (first.width() as u16, first.height() as u16);
            let mut enc = gif::Encoder::new(file, w, h, &[]).map_err(|e| e.to_string())?;
            enc.set_repeat(gif::Repeat::Infinite)
                .map_err(|e| e.to_string())?;
            // Round timestamps, not individual delays. GIF uses centiseconds
            // and most players clamp intervals shorter than two ticks.
            let rate = f64::from(fps.max(1));
            let mut previous = 0;
            for (i, f) in frames.iter().enumerate() {
                let end = ((i + 1) as f64 * 100.0 / rate).round() as u64;
                if end < previous + 2 && i + 1 < frames.len() {
                    continue;
                }
                let mut buf = f.as_raw().clone();
                let mut frame = gif::Frame::from_rgba_speed(w, h, &mut buf, 10);
                frame.delay = (end - previous).max(2) as u16;
                previous = end;
                frame.dispose = gif::DisposalMethod::Background;
                enc.write_frame(&frame).map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        ExportFormat::AnimatedWebp | ExportFormat::Apng | ExportFormat::ProResAlphaMov | ExportFormat::WebmAlpha => {
            export_via_ffmpeg(frames, fps, format, dest)
        }
    }
}

pub(crate) fn find_ffmpeg() -> String {
    if let Some(dir) = std::env::var_os("FFMPEG_DIR") {
        let cand = Path::new(&dir).join("bin").join("ffmpeg.exe");
        if cand.is_file() {
            return cand.to_string_lossy().into_owned();
        }
    }
    if let Some(dir) = option_env!("FFMPEG_DIR") {
        let cand = Path::new(dir).join("bin").join("ffmpeg.exe");
        if cand.is_file() {
            return cand.to_string_lossy().into_owned();
        }
    }
    "ffmpeg".to_owned()
}

fn export_via_ffmpeg(
    frames: &[RgbaImage],
    fps: u32,
    format: ExportFormat,
    dest: &Path,
) -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("concat-stk-exp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    for (i, frame) in frames.iter().enumerate() {
        frame
            .save_with_format(tmp.join(format!("f_{i:04}.png")), image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
    }
    let ffmpeg = find_ffmpeg();
    let mut cmd = Command::new(&ffmpeg);
    cmd.args(["-y", "-framerate", &fps.to_string(), "-i"])
        .arg(tmp.join("f_%04d.png"));
    match format {
        ExportFormat::ProResAlphaMov => {
            cmd.args(["-c:v", "prores_ks", "-profile:v", "4444", "-pix_fmt", "yuva444p10le"]);
        }
        ExportFormat::WebmAlpha => {
            cmd.args(["-c:v", "libvpx-vp9", "-pix_fmt", "yuva420p", "-b:v", "2M", "-auto-alt-ref", "0"]);
        }
        ExportFormat::AnimatedWebp => {
            cmd.args(["-c:v", "libwebp", "-lossless", "0", "-q:v", "85", "-loop", "0"]);
        }
        ExportFormat::Apng => {
            cmd.args(["-f", "apng", "-plays", "0"]);
        }
        _ => {}
    }
    cmd.arg(dest);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.stdout(Stdio::null()).stderr(Stdio::piped()).output();
    let _ = std::fs::remove_dir_all(&tmp);
    let out = out.map_err(|e| format!("failed launching ffmpeg: {e}"))?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ffmpeg export failed: {}", msg.lines().last().unwrap_or(&msg)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cartoon_reactions_move_and_preserve_alpha() {
        let sprite = DynamicImage::ImageRgba8(RgbaImage::from_pixel(32, 32, Rgba([32, 90, 160, 255])));
        for preset in [ProceduralPreset::HeartHop, ProceduralPreset::DizzyStars,
                       ProceduralPreset::PanicDash, ProceduralPreset::ComicBoom] {
            let spec = ProceduralSpec { preset, size: 96, fps: 12, duration: 1.0,
                transparent: true, ..Default::default() };
            let frames = render_frames(&sprite, &spec, &AtomicBool::new(false), &mut |_| {}).unwrap();
            assert_eq!(frames.len(), 12);
            assert!(frames[0] != frames[3]);
            assert!(frames.iter().all(|f| f.get_pixel(0, 0)[3] == 0));
            assert!(frames.iter().any(|f| f.pixels().any(|v| v[3] == 255 && v[0] > 38)));
        }
    }

    #[test]
    fn all_presets_render_and_export_gif_offline() {
        assert_eq!(ProceduralPreset::ALL.len(), 38);
        let sprite = DynamicImage::ImageRgba8(RgbaImage::from_pixel(32, 32, Rgba([225, 29, 72, 255])));
        let cancel = AtomicBool::new(false);
        for preset in ProceduralPreset::ALL {
            let spec = ProceduralSpec {
                preset,
                duration: 0.4,
                intensity: 1.0,
                fps: 10,
                playback: PlaybackMode::PingPong,
                transparent: true,
                size: 64,
            };
            let frames = render_frames(&sprite, &spec, &cancel, &mut |_| {}).expect("render ok");
            assert_eq!(frames.len(), 4);
            assert!(frames[1].pixels().any(|p| p[3] > 0));
        }
        let out = std::env::temp_dir().join("concat-proc-test.gif");
        let frames = render_frames(
            &sprite,
            &ProceduralSpec {
                duration: 0.3,
                fps: 10,
                size: 64,
                ..Default::default()
            },
            &cancel,
            &mut |_| {},
        )
        .unwrap();
        export_frames(&frames, 10, ExportFormat::Gif, &out).expect("gif export");
        assert!(std::fs::metadata(&out).unwrap().len() > 20);
        let _ = std::fs::remove_file(out);
    }
}
