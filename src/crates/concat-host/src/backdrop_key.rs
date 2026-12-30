//! Adaptive key for flat backdrops inside the visible clip rectangle.
/// Estimate each frame's dominant smooth backdrop. Ignore detailed
/// patches so a moving subject contributes less than an empty corner.
pub fn key(pixels: &mut [u8], w: usize, h: usize, tolerance: f32) -> bool {
    if w < 12 || h < 12 {
        return false;
    }
    let mut bins = vec![[0u32; 4]; 4096];
    let mut total = 0;
    for y in (4..h - 4).step_by(4) {
        for x in (4..w - 4).step_by(4) {
            let i = (y * w + x) * 4;
            let p = &pixels[i..i + 4];
            if p[3] < 128
                || [i - 16, i + 16, i - 16 * w, i + 16 * w]
                    .iter()
                    .any(|&j| (0..3).any(|k| p[k].abs_diff(pixels[j + k]) > 10))
            {
                continue;
            }
            let idx =
                ((p[0] as usize >> 4) << 8) | ((p[1] as usize >> 4) << 4) | (p[2] as usize >> 4);
            let weight = if x < w / 6 || x > 5 * w / 6 || y < h / 6 {
                3
            } else {
                1
            };
            for k in 0..3 {
                bins[idx][k] += weight * p[k] as u32;
            }
            bins[idx][3] += weight;
            total += weight;
        }
    }
    let b = bins.iter().max_by_key(|v| v[3]).unwrap();
    if b[3] < 4 || b[3] * 12 < total {
        return false;
    }
    let bg = [0, 1, 2].map(|k| b[k] as f32 / b[3] as f32);
    let limit = tolerance.clamp(5., 100.) * 0.75;
    let mut kept = 0;
    for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
        let x = i % w;
        let bar = (x < w / 50 || x >= w - w / 50) && p[0].max(p[1]).max(p[2]) < 24;
        let d = ((p[0] as f32 - bg[0]).powi(2)
            + (p[1] as f32 - bg[1]).powi(2)
            + (p[2] as f32 - bg[2]).powi(2))
            / 3.;
        let a = if bar {
            0.
        } else {
            ((d.sqrt() - limit * 0.48) / (limit * 0.65)).clamp(0., 1.)
        };
        p[3] = (p[3] as f32 * a * a * (3. - 2. * a)).round() as u8;
        kept += usize::from(p[3] > 128);
    }
    kept > 0
}
