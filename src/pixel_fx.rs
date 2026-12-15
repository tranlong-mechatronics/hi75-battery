//! 1:1 Native Rust port of Zeron's `apps/zgx/ui/ds/decode.luau` (`GLYPHS`, `cell_hash`,
//! `decoded`, superellipse `q4` front) + `ln.spark` and cached Kuromi background.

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
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn glyph(i: u32) -> (u32, u32) {
    match i {
        1 => (402653184, 12),
        2 => (1015808, 0),
        3 => (139432064, 0),
        4 => (340083712, 17),
        5 => (581052977, 17),
        6 => (35078671, 30),
        7 => (588727854, 14),
        8 => (597347886, 14),
        9 => (368409930, 10),
        10 => (561700398, 15),
        _ => (0, 0),
    }
}

#[inline]
fn cell_hash(cx: u32, cy: u32) -> f32 {
    let mut h = cx
        .wrapping_mul(1664525)
        .wrapping_add(cy.wrapping_mul(1013904223))
        .wrapping_add(0x9e3779b9);
    h ^= h >> 16;
    h = h.wrapping_mul(2246822519);
    h ^= h >> 13;
    h = h.wrapping_mul(3266489917);
    h ^= h >> 16;
    (h & 16777215) as f32 / 16777216.0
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

    let breath = (tick as f32 * 0.045).sin() * 0.5 + 0.5;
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

/// 1:1 Native Rust port of Zeron's `apps/zgx/ui/ds/decode.luau` shader across the ENTIRE frame!
/// `progress` runs `0.0 -> 1.0` (mapped to `r.x = 0.0 -> 2.15`, `band = 0.45`, `ragged = 0.14`).
pub fn render_zeron_decode_bgra(
    src_bgra: &[u8],
    dst_bgra: &mut [u8],
    width_px: u32,
    height_px: u32,
    scale: f32,
    progress: f32,
    origin_x: f32,
    origin_y: f32,
    light: bool,
) {
    let w = width_px as i32;
    let h = height_px as i32;
    let px_size = (2.0 * scale).max(1.0);
    let cell_w = 6.0 * px_size;
    let cell_h = 8.0 * px_size;
    let half_w = w as f32 * 0.5;
    let half_h = h as f32 * 0.5;
    let orig_x = origin_x * scale;
    let orig_y = origin_y * scale;

    // `decode.luau`: band = 0.45, ragged = 0.14, front = 0.0 -> 2.25
    let front = progress.clamp(0.0, 1.0) * 2.25;
    let band = 0.45;
    let ragged = 0.14;

    let cols = ((w as f32) / cell_w).ceil() as u32;
    let rows = ((h as f32) / cell_h).ceil() as u32;

    for cy in 0..rows {
        for cx in 0..cols {
            let mid_x = (cx as f32 + 0.5) * cell_w;
            let mid_y = (cy as f32 + 0.5) * cell_h;
            let sx = (mid_x as i32).clamp(0, w - 1);
            let sy = (mid_y as i32).clamp(0, h - 1);
            let s_idx = ((sy * w + sx) * 4) as usize;
            let at_a = src_bgra[s_idx + 3] as f32 / 255.0;
            if at_a <= 0.01 {
                continue;
            }
            let at_b = src_bgra[s_idx] as f32 / 255.0;
            let at_g = src_bgra[s_idx + 1] as f32 / 255.0;
            let at_r = src_bgra[s_idx + 2] as f32 / 255.0;

            let qcx = (mid_x - orig_x).abs() / half_w.max(1.0);
            let qcy = (mid_y - orig_y).abs() / half_h.max(1.0);
            let qc4 = qcx.powi(4) + qcy.powi(4);
            let into = (front - qc4.sqrt().sqrt() + (cell_hash(cx, cy) - 0.5) * ragged) / band;

            let glyph_alpha = if cell_hash(cx.wrapping_add(77), cy.wrapping_add(13))
                < into.clamp(0.0, 1.0).powf(0.7)
            {
                smoothstep(0.0, 0.6, into) * (1.0 - smoothstep(1.2, 2.4, into))
            } else {
                0.0
            };

            let mut index = {
                let luma = at_r * 0.299 + at_g * 0.587 + at_b * 0.114;
                (((luma * at_a - 0.3) / 0.65).clamp(0.0, 1.0).powf(1.6) * 10.999) as u32
            };
            if into < 1.0 {
                let s = (into.max(0.0) * 12.0) as u32;
                index = 1 + (cell_hash(cx.wrapping_add(s * 7 + 1), cy.wrapping_add(s)) * 9.999) as u32;
            }
            let g = glyph(index);

            let peak = at_r.max(at_g).max(at_b);
            let t_ink = smoothstep(0.15, 0.5, peak);
            let (base_ir, base_ig, base_ib) = if light {
                (0.48, 0.33, 0.77) // Zeron light accent ink
            } else {
                (0.80, 0.78, 1.00) // Zeron dark pale lilac ink from decode.luau
            };
            let inv_peak = 1.0 / peak.max(0.001);
            let ink_r = base_ir + (at_r * inv_peak - base_ir) * t_ink;
            let ink_g = base_ig + (at_g * inv_peak - base_ig) * t_ink;
            let ink_b = base_ib + (at_b * inv_peak - base_ib) * t_ink;

            let x0 = (cx as f32 * cell_w).floor() as i32;
            let y0 = (cy as f32 * cell_h).floor() as i32;
            let x1 = ((cx as f32 + 1.0) * cell_w).ceil() as i32;
            let y1 = ((cy as f32 + 1.0) * cell_h).ceil() as i32;

            for py in y0.max(0)..y1.min(h) {
                let qy = (py as f32 - orig_y).abs() / half_h.max(1.0);
                let qy4 = qy.powi(4);
                let fp_y = (((py as f32 - cy as f32 * cell_h) / px_size).floor().max(0.0)) as u32;

                for px in x0.max(0)..x1.min(w) {
                    let idx = ((py * w + px) * 4) as usize;
                    let own_a = src_bgra[idx + 3] as f32 / 255.0;
                    if own_a <= 0.001 {
                        continue;
                    }
                    let qx = (px as f32 - orig_x).abs() / half_w.max(1.0);
                    let behind = (front - (qx.powi(4) + qy4).sqrt().sqrt()) / band;

                    let shown = smoothstep(0.35, 1.35, behind);
                    let clean = smoothstep(1.2, 2.4, behind);

                    let fp_x = (((px as f32 - cx as f32 * cell_w) / px_size).floor().max(0.0)) as u32;
                    let lit = if fp_x < 5 && fp_y < 7 {
                        let bits = if fp_y < 6 { g.0 >> (fp_y * 5) } else { g.1 };
                        ((bits >> (4 - fp_x)) & 1) as f32
                    } else {
                        0.0
                    };

                    let k = lit * glyph_alpha * (1.0 - 0.35 * shown);
                    let pa = own_a * shown;
                    let a = (k + pa * (1.0 - k)).clamp(0.0, 1.0);
                    if a <= 0.001 {
                        dst_bgra[idx] = 0;
                        dst_bgra[idx + 1] = 0;
                        dst_bgra[idx + 2] = 0;
                        dst_bgra[idx + 3] = 0;
                        continue;
                    }
                    let pr_mul = 0.88 + 0.12 * clean;
                    let own_b = (src_bgra[idx] as f32 / (own_a * 255.0)) * pr_mul;
                    let own_g = (src_bgra[idx + 1] as f32 / (own_a * 255.0)) * pr_mul;
                    let own_r = (src_bgra[idx + 2] as f32 / (own_a * 255.0)) * pr_mul;

                    let out_r = (ink_r * k + own_r * pa * (1.0 - k)).clamp(0.0, 1.0);
                    let out_g = (ink_g * k + own_g * pa * (1.0 - k)).clamp(0.0, 1.0);
                    let out_b = (ink_b * k + own_b * pa * (1.0 - k)).clamp(0.0, 1.0);

                    dst_bgra[idx + 2] = (out_r * 255.0).round() as u8;
                    dst_bgra[idx + 1] = (out_g * 255.0).round() as u8;
                    dst_bgra[idx] = (out_b * 255.0).round() as u8;
                    dst_bgra[idx + 3] = (a * 255.0).round() as u8;
                }
            }
        }
    }
}
