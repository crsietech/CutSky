// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Live pure-Rust color scopes (Luma Histogram, RGB Parade, Waveform, and
//! Vectorscope) rendered directly from a monitor RGBA frame.

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

pub const SCOPE_W: u32 = 384;
pub const SCOPE_H: u32 = 108;

/// Renders a 3-panel color scope strip (`RGB Parade | Luma Waveform |
/// Histogram & Vectorscope`) from `rgba` (`w × h × 4`).
pub fn render(rgba: &[u8], w: u32, h: u32) -> Option<Image> {
    if w == 0 || h == 0 || rgba.len() < (w as usize) * (h as usize) * 4 {
        return None;
    }
    let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(SCOPE_W, SCOPE_H);
    let buf = out.make_mut_bytes();
    for px in buf.chunks_exact_mut(4) {
        px.copy_from_slice(&[12, 12, 16, 224]);
    }
    let panel_w = SCOPE_W / 3; // 128 px per panel
    let top = 4u32;
    let plot_h = SCOPE_H - 8; // 100 px

    // Subtle 25/50/75% graticule lines & panel dividers.
    for p in 1..3 {
        let x = p * panel_w;
        for y in 0..SCOPE_H {
            set_px(buf, x, y, [52, 54, 62, 255]);
        }
    }
    for pct in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
        let y = top + ((1.0 - pct) * (plot_h - 1) as f32).round() as u32;
        for x in 2..(SCOPE_W - 2) {
            if x % 4 < 2 {
                set_px(buf, x, y, [42, 44, 52, 255]);
            }
        }
    }

    let step_x = (w / 128).max(1);
    let step_y = (h / 96).max(1);
    let mut hist = [0u32; 64];

    for y in (0..h).step_by(step_y as usize) {
        for x in (0..w).step_by(step_x as usize) {
            let i = ((y * w + x) * 4) as usize;
            let (r, g, b) = (rgba[i], rgba[i + 1], rgba[i + 2]);
            let xf = x as f32 / w.max(1) as f32;

            // Panel 0: RGB Parade (R, G, B thirds side-by-side).
            let sub_w = panel_w / 3;
            let px_sub = (xf * (sub_w - 1) as f32) as u32;
            let ry = top + ((255 - r) as u32 * (plot_h - 1)) / 255;
            let gy = top + ((255 - g) as u32 * (plot_h - 1)) / 255;
            let by = top + ((255 - b) as u32 * (plot_h - 1)) / 255;
            add_px(buf, px_sub, ry, [28, 4, 4]);
            add_px(buf, sub_w + px_sub, gy, [4, 28, 6]);
            add_px(buf, sub_w * 2 + px_sub, by, [6, 10, 32]);

            // Panel 1: Luma Waveform (Rec. 709).
            let luma = (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32).clamp(0.0, 255.0);
            let wx = panel_w + (xf * (panel_w - 2) as f32) as u32;
            let wy = top + ((255.0 - luma) * (plot_h - 1) as f32 / 255.0) as u32;
            add_px(buf, wx, wy, [18, 26, 22]);

            hist[((luma / 256.0) * 64.0).clamp(0.0, 63.0) as usize] += 1;

            // Panel 2: Vectorscope (right half) + Histogram (left half).
            let cb = -0.1687 * r as f32 - 0.3313 * g as f32 + 0.5 * b as f32;
            let cr = 0.5 * r as f32 - 0.4187 * g as f32 - 0.0813 * b as f32;
            let vc_cx = (panel_w * 2 + panel_w / 2) as f32;
            let vc_cy = (SCOPE_H / 2) as f32;
            let radius = (plot_h as f32 * 0.45).min(panel_w as f32 * 0.42);
            let vx = (vc_cx + (cb / 128.0) * radius) as i32;
            let vy = (vc_cy - (cr / 128.0) * radius) as i32;
            if vx >= (panel_w * 2) as i32 && vx < SCOPE_W as i32 && vy >= 0 && vy < SCOPE_H as i32 {
                add_px(buf, vx as u32, vy as u32, [10, 28, 20]);
            }
        }
    }

    // Crosshair + subtle circle tint inside vectorscope panel.
    let vc_cx = panel_w * 2 + panel_w / 2;
    let vc_cy = SCOPE_H / 2;
    for d in -40i32..=40 {
        let xx = (vc_cx as i32 + d) as u32;
        let yy = (vc_cy as i32 + d) as u32;
        if d % 4 == 0 {
            if xx >= panel_w * 2 && xx < SCOPE_W {
                set_px(buf, xx, vc_cy, [56, 60, 72, 255]);
            }
            if yy >= top && yy < top + plot_h {
                set_px(buf, vc_cx, yy, [56, 60, 72, 255]);
            }
        }
    }

    // Overlay Luma Histogram along the bottom 28 px of Panel 1 (crisp readout).
    let max_bin = (*hist.iter().max().unwrap_or(&1)).max(1) as f32;
    for (bin, count) in hist.iter().enumerate() {
        let bar_h = ((*count as f32 / max_bin) * 26.0).round() as u32;
        let x0 = panel_w + (bin as u32 * 2);
        for dy in 0..bar_h {
            let y = SCOPE_H - 4 - dy;
            add_px(buf, x0, y, [32, 34, 42]);
            add_px(buf, x0 + 1, y, [32, 34, 42]);
        }
    }

    Some(Image::from_rgba8(out))
}

#[inline]
fn set_px(buf: &mut [u8], x: u32, y: u32, rgba: [u8; 4]) {
    if x >= SCOPE_W || y >= SCOPE_H {
        return;
    }
    let i = ((y * SCOPE_W + x) * 4) as usize;
    buf[i..i + 4].copy_from_slice(&rgba);
}

#[inline]
fn add_px(buf: &mut [u8], x: u32, y: u32, rgb: [u8; 3]) {
    if x >= SCOPE_W || y >= SCOPE_H {
        return;
    }
    let i = ((y * SCOPE_W + x) * 4) as usize;
    buf[i] = buf[i].saturating_add(rgb[0]);
    buf[i + 1] = buf[i + 1].saturating_add(rgb[1]);
    buf[i + 2] = buf[i + 2].saturating_add(rgb[2]);
    buf[i + 3] = 240;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_scopes_from_rgba_frame() {
        let mut frame = vec![0u8; 64 * 64 * 4];
        for (i, px) in frame.chunks_exact_mut(4).enumerate() {
            px[0] = (i % 256) as u8;
            px[1] = ((i * 3) % 256) as u8;
            px[2] = ((i * 7) % 256) as u8;
            px[3] = 255;
        }
        let img = render(&frame, 64, 64).expect("scope image");
        assert_eq!(img.size().width, SCOPE_W);
        assert_eq!(img.size().height, SCOPE_H);
    }
}
