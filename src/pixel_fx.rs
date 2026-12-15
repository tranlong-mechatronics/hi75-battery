//! Ported from UX Pilot Labs `effect.js` (`Qa` 4x4 Bayer dither, `ln.spark`, `re` cubic ease-out)
//! with pre-resized sprite caching for locked 60Hz (<1.5ms/frame) native BGRA compositing.

use std::sync::{Mutex, OnceLock};

const BAYER_4X4: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];

const SPARK_7X7: [&str; 7] = [
    "0001000",
    "0001000",
    "0011100",
    "1111111",
    "0011100",
    "0001000",
    "0001000",
];

#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    1.0 - (1.0 - c).powi(3)
}

#[inline]
fn blend_pixel_bgra(
    canvas: &mut [u8],
    canvas_w: u32,
    canvas_h: u32,
    x: i32,
    y: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    if x < 0 || y < 0 || x >= canvas_w as i32 || y >= canvas_h as i32 || a == 0 {
        return;
    }
    let idx = ((y as u32 * canvas_w + x as u32) * 4) as usize;
    let sa = a as u32;
    let sr = (r as u32 * sa + 127) / 255;
    let sg = (g as u32 * sa + 127) / 255;
    let sb = (b as u32 * sa + 127) / 255;

    let db = canvas[idx] as u32;
    let dg = canvas[idx + 1] as u32;
    let dr = canvas[idx + 2] as u32;
    let da = canvas[idx + 3] as u32;

    let inv_sa = 255 - sa;
    canvas[idx] = (sb + (db * inv_sa + 127) / 255).min(255) as u8;
    canvas[idx + 1] = (sg + (dg * inv_sa + 127) / 255).min(255) as u8;
    canvas[idx + 2] = (sr + (dr * inv_sa + 127) / 255).min(255) as u8;
    canvas[idx + 3] = (sa + (da * inv_sa + 127) / 255).min(255) as u8;
}

fn get_resized_kuromi_bg(src: &image::RgbaImage, target_h: u32) -> image::RgbaImage {
    static CACHE: OnceLock<Mutex<Option<(u32, image::RgbaImage)>>> = OnceLock::new();
    let mutex = CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = mutex.lock().unwrap();
    if let Some((cached_h, ref img)) = *guard {
        if cached_h == target_h {
            return img.clone();
        }
    }
    let target_w = ((src.width() as f32 / src.height().max(1) as f32) * target_h as f32)
        .round()
        .max(1.0) as u32;
    let resized = image::imageops::resize(
        src,
        target_w,
        target_h,
        image::imageops::FilterType::Lanczos3,
    );
    *guard = Some((target_h, resized.clone()));
    resized
}

/// Composites `src` as a smooth 60Hz animated background watermark on the main flyout page,
/// clipped inside the flyout's rounded bounds, with floating pixel-matrix sparkles (`ln.spark`).
pub fn blit_kuromi_bg_bgra(
    canvas: &mut [u8],
    canvas_w: u32,
    canvas_h: u32,
    src: &image::RgbaImage,
    flyout_w: f32,
    flyout_h: f32,
    scale: f32,
    tick: u32,
    light: bool,
) {
    let target_h = (196.0 * scale).round().max(1.0) as u32;
    let resized = get_resized_kuromi_bg(src, target_h);
    let target_w = resized.width();

    // Smooth 60Hz sinusoidal float (~2.4s period)
    let bob = ((tick as f32 * 0.042).sin() * 4.0 * scale).round() as i32;
    let dst_x = ((flyout_w - 18.0) * scale).round() as i32 - target_w as i32;
    let dst_y = ((flyout_h - 14.0) * scale).round() as i32 - target_h as i32 + bob;

    let min_x = (6.0 * scale).round() as i32;
    let max_x = ((flyout_w - 6.0) * scale).round() as i32;
    let min_y = (56.0 * scale).round() as i32;
    let max_y = ((flyout_h - 6.0) * scale).round() as i32;

    let alpha_mul: u32 = if light { 38 } else { 44 };

    for sy in 0..target_h as i32 {
        let cy = dst_y + sy;
        if cy < min_y || cy >= max_y || cy >= canvas_h as i32 {
            continue;
        }
        for sx in 0..target_w as i32 {
            let cx = dst_x + sx;
            if cx < min_x || cx >= max_x || cx >= canvas_w as i32 {
                continue;
            }
            let p = resized.get_pixel(sx as u32, sy as u32);
            let sa = (p[3] as u32 * alpha_mul) / 255;
            if sa == 0 {
                continue;
            }
            blend_pixel_bgra(canvas, canvas_w, canvas_h, cx, cy, p[0], p[1], p[2], sa as u8);
        }
    }

    // Smooth 60Hz UX Pilot pixel-matrix sparkles (`ln.spark`) around Kuromi
    let spark_spots: [(f32, f32, f32); 3] = [
        (flyout_w - 38.0, 176.0, 0.0),
        (flyout_w - 146.0, 214.0, 2.1),
        (flyout_w - 28.0, 260.0, 4.2),
    ];
    let pitch = (2.2 * scale).round().max(1.0) as i32;
    let cell = (1.6 * scale).round().max(1.0) as i32;
    let (sr, sg, sb) = if light { (122, 85, 196) } else { (167, 139, 250) };

    for (ox, oy, phase) in spark_spots {
        let pulse = ((tick as f32 * 0.055 + phase).sin() * 0.5 + 0.5).powi(2);
        let alpha = (pulse * 135.0).round() as u8;
        if alpha < 10 {
            continue;
        }
        let bx = (ox * scale).round() as i32;
        let by = (oy * scale).round() as i32;
        for (ry, row) in SPARK_7X7.iter().enumerate() {
            for (rx, ch) in row.bytes().enumerate() {
                if ch == b'1' {
                    for dy in 0..cell {
                        for dx in 0..cell {
                            blend_pixel_bgra(
                                canvas,
                                canvas_w,
                                canvas_h,
                                bx + rx as i32 * pitch + dx,
                                by + ry as i32 * pitch + dy,
                                sr,
                                sg,
                                sb,
                                alpha,
                            );
                        }
                    }
                }
            }
        }
    }
}

/// Applies the authentic UX Pilot `effect.js` Bayer 4x4 ordered dither reveal (`Qa`)
/// cleanly across the Hero card without drawing duplicate overlapping text.
pub fn render_refresh_dither_bgra(
    canvas: &mut [u8],
    canvas_w: u32,
    canvas_h: u32,
    scale: f32,
    progress: f32,
    light: bool,
) {
    let p = ease_out_cubic(progress);
    let card_x = (18.0 * scale).round() as i32;
    let card_y = (62.0 * scale).round() as i32;
    let card_w = (280.0 * scale).round() as i32;
    let card_h = (90.0 * scale).round() as i32;

    let block = (3.0 * scale).round().max(2.0) as i32;
    let (ar, ag, ab) = if light { (122, 85, 196) } else { (167, 139, 250) };

    // Clean Bayer 4x4 dither shimmer sweeping smoothly across the Hero card
    let cols = card_w / block;
    let rows = card_h / block;
    for gy in 0..rows {
        for gx in 0..cols {
            let nx = gx as f32 / cols.max(1) as f32;
            let dist = (nx - p * 1.15).abs();
            if dist > 0.24 {
                continue;
            }
            let band = 1.0 - dist / 0.24;
            let threshold = (BAYER_4X4[((gx & 3) + 4 * (gy & 3)) as usize] as f32 + 0.5) / 16.0;
            if band > threshold {
                let a = (band * band * 95.0).round() as u8;
                let px = card_x + gx * block;
                let py = card_y + gy * block;
                for dy in 0..block {
                    for dx in 0..block {
                        if px + dx < canvas_w as i32 && py + dy < canvas_h as i32 {
                            blend_pixel_bgra(canvas, canvas_w, canvas_h, px + dx, py + dy, ar, ag, ab, a);
                        }
                    }
                }
            }
        }
    }
}
