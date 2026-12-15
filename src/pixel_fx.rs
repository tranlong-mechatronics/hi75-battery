//! 1:1 Native Rust port of UX Pilot Labs `effect.js` full-frame WebGL2 radial wave,
//! pixel-grid landing (`uPitch`), chromatic aberration (`bulged`), and `ln.spark`
//! with zero-copy cached sprites for 60Hz performance.

use std::sync::{Mutex, OnceLock};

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
fn hash2(cx: f32, cy: f32) -> f32 {
    let v = (cx * 12.9898 + cy * 78.233).sin() * 43758.5453;
    v - v.floor()
}

#[inline]
fn sample_bgra(src: &[u8], w: i32, h: i32, x: i32, y: i32) -> [f32; 4] {
    let cx = x.clamp(0, w - 1);
    let cy = y.clamp(0, h - 1);
    let idx = ((cy * w + cx) * 4) as usize;
    [
        src[idx + 2] as f32 / 255.0,
        src[idx + 1] as f32 / 255.0,
        src[idx] as f32 / 255.0,
        src[idx + 3] as f32 / 255.0,
    ]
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

struct CachedSprite {
    target_h: u32,
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

fn with_cached_kuromi<F: FnOnce(u32, u32, &[u8])>(src: &image::RgbaImage, target_h: u32, f: F) {
    static CACHE: OnceLock<Mutex<Option<CachedSprite>>> = OnceLock::new();
    let mutex = CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = mutex.lock().unwrap();
    let needs_rebuild = match *guard {
        Some(ref c) => c.target_h != target_h,
        None => true,
    };
    if needs_rebuild {
        let target_w = ((src.width() as f32 / src.height().max(1) as f32) * target_h as f32)
            .round()
            .max(1.0) as u32;
        let resized = image::imageops::resize(
            src,
            target_w,
            target_h,
            image::imageops::FilterType::Lanczos3,
        );
        *guard = Some(CachedSprite {
            target_h,
            w: resized.width(),
            h: resized.height(),
            rgba: resized.into_raw(),
        });
    }
    if let Some(ref c) = *guard {
        f(c.w, c.h, &c.rgba);
    }
}

/// Composites `src` as a smooth 60Hz background watermark on the main flyout page,
/// clipped inside the flyout's rounded bounds, with smooth 60Hz `ln.spark` twinkle.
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
    let min_x = (6.0 * scale).round() as i32;
    let max_x = ((flyout_w - 6.0) * scale).round() as i32;
    let min_y = (56.0 * scale).round() as i32;
    let max_y = ((flyout_h - 6.0) * scale).round() as i32;

    // Smooth breathing opacity (12% -> 20% @ 60Hz, zero choppy 1px integer jitter)
    let breath = ((tick as f32 * 0.045).sin() * 0.5 + 0.5);
    let base_alpha: u32 = if light { 32 } else { 36 };
    let alpha_mul: u32 = base_alpha + (breath * 18.0).round() as u32;

    with_cached_kuromi(src, target_h, |target_w, target_h, rgba| {
        let dst_x = ((flyout_w - 18.0) * scale).round() as i32 - target_w as i32;
        let dst_y = ((flyout_h - 14.0) * scale).round() as i32 - target_h as i32;

        for sy in 0..target_h as i32 {
            let cy = dst_y + sy;
            if cy < min_y || cy >= max_y || cy >= canvas_h as i32 {
                continue;
            }
            let row_off = sy as usize * target_w as usize * 4;
            for sx in 0..target_w as i32 {
                let cx = dst_x + sx;
                if cx < min_x || cx >= max_x || cx >= canvas_w as i32 {
                    continue;
                }
                let p_off = row_off + sx as usize * 4;
                let sa = (rgba[p_off + 3] as u32 * alpha_mul) / 255;
                if sa == 0 {
                    continue;
                }
                blend_pixel_bgra(
                    canvas,
                    canvas_w,
                    canvas_h,
                    cx,
                    cy,
                    rgba[p_off],
                    rgba[p_off + 1],
                    rgba[p_off + 2],
                    sa as u8,
                );
            }
        }
    });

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
        let alpha = (pulse * 145.0).round() as u8;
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

/// 1:1 port of the full-frame GLSL shader in `effect.js` (`aheadOfFront` + `bulged` chromatic split
/// + white-first pixel-grid landing + glint) applied across the ENTIRE flyout frame from `origin`.
pub fn render_full_frame_wave_bgra(
    src_bgra: &[u8],
    dst_bgra: &mut [u8],
    width_px: u32,
    height_px: u32,
    scale: f32,
    progress: f32,
    origin_x: f32,
    origin_y: f32,
) {
    let w = width_px as i32;
    let h = height_px as i32;
    let t = progress.clamp(0.0, 1.0);

    // Shader timing & wave parameters matching `effect.js`
    let u_pitch = (3.0 * scale).round().max(2.0);
    let pitch_i = u_pitch as i32;
    let u_target_x = origin_x * scale;
    let u_target_y = origin_y * scale;
    let u_reach = 430.0 * scale;
    let u_front = ease_out_cubic(t) * u_reach;
    let u_push = (1.0 - t) * 14.0 * scale;
    let u_swell = 14.0 * scale * (1.0 - t * 0.6);
    let u_clock = t * 6.0;
    let u_wave = 0.42;
    let u_jitter = 0.08;
    let u_fall = 0.28;
    let u_since = t * 0.78;

    let cols = (w + pitch_i - 1) / pitch_i;
    let rows = (h + pitch_i - 1) / pitch_i;

    for cy in 0..rows {
        let y0 = cy * pitch_i;
        let y1 = (y0 + pitch_i).min(h);
        let mid_y = y0 as f32 + 0.5 * u_pitch;

        for cx in 0..cols {
            let x0 = cx * pitch_i;
            let x1 = (x0 + pitch_i).min(w);
            let mid_x = x0 as f32 + 0.5 * u_pitch;

            let rel_x = mid_x - u_target_x;
            let rel_y = mid_y - u_target_y;
            let r = (rel_x * rel_x + rel_y * rel_y).sqrt().max(0.001);
            let out_x = rel_x / r;
            let out_y = rel_y / r;
            let a = rel_y.atan2(rel_x);

            // `aheadOfFront` from effect.js
            let d = r - u_front
                + u_swell * (0.6 * (2.0 * a + u_clock * 1.15).sin()
                    + 0.4 * (3.0 * a - u_clock * 1.45 + 1.9).sin());
            let b = d / if d > 0.0 { 26.0 * scale } else { 40.0 * scale };
            let denom = (1.0 + b * b) * (1.0 + b * b);
            let move_x = out_x * u_push / denom;
            let move_y = out_y * u_push / denom;

            // `reached`, `land`, `k`, `glint` from effect.js
            let reached = 1.0 - (1.0 - (r / u_reach).clamp(0.0, 1.0)).powf(1.0 / 4.6);
            let land = u_wave * reached + u_jitter * hash2(cx as f32, cy as f32);
            let k = (u_since - land) / u_fall;

            let part_x = move_x * 0.55;
            let part_y = move_y * 0.55;
            let has_split = (part_x * part_x + part_y * part_y) >= 0.15;

            let k_ease = if k > 0.0 { ease_out_cubic(k) } else { 0.0 };
            let glint = if k >= 1.0 {
                (1.0 - (u_since - land - u_fall) / 0.22).max(0.0) * 0.38
            } else {
                0.0
            };

            for py in y0..y1 {
                for px in x0..x1 {
                    let idx = ((py * w + px) * 4) as usize;
                    let orig_a = src_bgra[idx + 3];
                    if orig_a == 0 {
                        continue;
                    }
                    if k <= 0.0 {
                        continue;
                    }

                    let sx = px as f32 - move_x;
                    let sy = py as f32 - move_y;

                    let (mut cr, mut cg, mut cb, ca) = if !has_split {
                        let c = sample_bgra(src_bgra, w, h, sx.round() as i32, sy.round() as i32);
                        (c[0], c[1], c[2], c[3])
                    } else {
                        let a_s = sample_bgra(
                            src_bgra,
                            w,
                            h,
                            (sx - part_x).round() as i32,
                            (sy - part_y).round() as i32,
                        );
                        let b_s = sample_bgra(
                            src_bgra,
                            w,
                            h,
                            (sx - part_x / 3.0).round() as i32,
                            (sy - part_y / 3.0).round() as i32,
                        );
                        let c_s = sample_bgra(
                            src_bgra,
                            w,
                            h,
                            (sx + part_x / 3.0).round() as i32,
                            (sy + part_y / 3.0).round() as i32,
                        );
                        let d_s = sample_bgra(
                            src_bgra,
                            w,
                            h,
                            (sx + part_x).round() as i32,
                            (sy + part_y).round() as i32,
                        );
                        let r_c = a_s[0] * 0.55 + b_s[0] * 0.35 + c_s[0] * 0.10;
                        let g_c = a_s[1] * 0.05 + b_s[1] * 0.45 + c_s[1] * 0.45 + d_s[1] * 0.05;
                        let b_c = b_s[2] * 0.10 + c_s[2] * 0.35 + d_s[2] * 0.55;
                        let a_c = (a_s[3] + d_s[3]) * 0.2 + (b_s[3] + c_s[3]) * 0.3;
                        (r_c, g_c, b_c, a_c)
                    };

                    // White-first landing + glint flash from `effect.js`
                    cr = 1.0 + (cr - 1.0) * k_ease;
                    cg = 1.0 + (cg - 1.0) * k_ease;
                    cb = 1.0 + (cb - 1.0) * k_ease;
                    if glint > 0.0 {
                        cr += (1.0 - cr) * glint;
                        cg += (1.0 - cg) * glint;
                        cb += (1.0 - cb) * glint;
                    }

                    let alpha = (orig_a as f32 / 255.0).min(ca) * (0.45 + 0.55 * k.min(1.0));
                    let a_u8 = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
                    dst_bgra[idx + 2] = (cr.clamp(0.0, 1.0) * a_u8 as f32).round() as u8;
                    dst_bgra[idx + 1] = (cg.clamp(0.0, 1.0) * a_u8 as f32).round() as u8;
                    dst_bgra[idx] = (cb.clamp(0.0, 1.0) * a_u8 as f32).round() as u8;
                    dst_bgra[idx + 3] = a_u8;
                }
            }
        }
    }
}
