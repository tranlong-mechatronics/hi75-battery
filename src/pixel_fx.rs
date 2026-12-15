//! Ported directly from UX Pilot Labs `effect.js` (`Qa` 4x4 Bayer dither, `cr` 5x7 pixel font,
//! `ln.spark`, `re` cubic ease-out, `kt` deterministic hash) for native premultiplied BGRA.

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

fn glyph_5x7(ch: char) -> [&'static str; 7] {
    match ch {
        '0' => ["01110", "10001", "10011", "10101", "11001", "10001", "01110"],
        '1' => ["00100", "01100", "00100", "00100", "00100", "00100", "01110"],
        '2' => ["01110", "10001", "00001", "00010", "00100", "01000", "11111"],
        '3' => ["11110", "00001", "00001", "01110", "00001", "00001", "11110"],
        '4' => ["00010", "00110", "01010", "10010", "11111", "00010", "00010"],
        '5' => ["11111", "10000", "11110", "00001", "00001", "10001", "01110"],
        '6' => ["00110", "01000", "10000", "11110", "10001", "10001", "01110"],
        '7' => ["11111", "00001", "00010", "00100", "01000", "01000", "01000"],
        '8' => ["01110", "10001", "10001", "01110", "10001", "10001", "01110"],
        '9' => ["01110", "10001", "10001", "01111", "00001", "00010", "01100"],
        '%' => ["11001", "11010", "00010", "00100", "01000", "01011", "10011"],
        '-' => ["00000", "00000", "00000", "11111", "00000", "00000", "00000"],
        _ => ["00000", "00000", "00000", "00000", "00000", "00000", "00000"],
    }
}

#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    1.0 - (1.0 - c).powi(3)
}

#[inline]
pub fn hash_kt(x: f32, y: f32, seed: f32) -> f32 {
    let v = (x * 127.1 + y * 311.7 + seed * 74.7).sin() * 43758.5453;
    v - v.floor()
}

#[inline]
fn blend_pixel_bgra(canvas: &mut [u8], canvas_w: u32, canvas_h: u32, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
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

/// Composites `src` as a soft animated background watermark on the main flyout page,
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
    let target_w = ((src.width() as f32 / src.height().max(1) as f32) * target_h as f32)
        .round()
        .max(1.0) as u32;
    let resized = image::imageops::resize(
        src,
        target_w,
        target_h,
        image::imageops::FilterType::Lanczos3,
    );

    // Gentle floating vertical bob (4px amplitude)
    let bob = ((tick as f32 * 0.12).sin() * 3.5 * scale).round() as i32;
    let dst_x = ((flyout_w - 18.0) * scale).round() as i32 - target_w as i32;
    let dst_y = ((flyout_h - 14.0) * scale).round() as i32 - target_h as i32 + bob;

    let min_x = (6.0 * scale).round() as i32;
    let max_x = ((flyout_w - 6.0) * scale).round() as i32;
    let min_y = (56.0 * scale).round() as i32;
    let max_y = ((flyout_h - 6.0) * scale).round() as i32;

    let alpha_mul: u32 = if light { 38 } else { 42 }; // ~15-16% subtle watermark behind cards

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

    // Subtle animated UX Pilot pixel-matrix sparkles (`ln.spark`) around Kuromi
    let spark_spots: [(f32, f32, f32); 3] = [
        (flyout_w - 38.0, 176.0, 0.0),
        (flyout_w - 146.0, 214.0, 2.1),
        (flyout_w - 28.0, 260.0, 4.2),
    ];
    let pitch = (2.2 * scale).round().max(1.0) as i32;
    let cell = (1.6 * scale).round().max(1.0) as i32;
    let (sr, sg, sb) = if light { (122, 85, 196) } else { (167, 139, 250) };

    for (ox, oy, phase) in spark_spots {
        let pulse = ((tick as f32 * 0.14 + phase).sin() * 0.5 + 0.5).powi(2);
        let alpha = (pulse * 130.0).round() as u8;
        if alpha < 12 {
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

/// Renders the UX Pilot Labs `effect.js` Bayer 4x4 pixel-dither + rolling 5x7 pixel-matrix
/// overlay across the Hero card when the user clicks "Làm mới" (`progress` in 0.0..=1.0).
pub fn render_refresh_dither_bgra(
    canvas: &mut [u8],
    canvas_w: u32,
    canvas_h: u32,
    scale: f32,
    progress: f32,
    battery_opt: Option<u8>,
    light: bool,
) {
    let p = ease_out_cubic(progress);
    let card_x = (16.0 * scale).round() as i32;
    let card_y = (60.0 * scale).round() as i32;
    let card_w = (284.0 * scale).round() as i32;
    let card_h = (94.0 * scale).round() as i32;

    let pitch = (3.0 * scale).round().max(2.0) as i32;
    let cell = (2.0 * scale).round().max(1.0) as i32;

    let (ar, ag, ab) = if light { (122, 85, 196) } else { (146, 119, 176) };
    let (wr, wg, wb) = if light { (27, 27, 29) } else { (237, 237, 239) };

    // 1) Bayer 4x4 dither wave sweeping left-to-right across the Hero card
    let cols = card_w / pitch;
    let rows = card_h / pitch;
    for gy in 0..rows {
        for gx in 0..cols {
            let nx = gx as f32 / cols.max(1) as f32;
            let wave = (p * 1.4 - nx * 0.45).clamp(0.0, 1.0);
            let intensity = if wave < 0.5 { wave * 2.0 } else { (1.0 - wave) * 2.0 };
            if intensity <= 0.05 {
                continue;
            }
            let threshold = (BAYER_4X4[((gx & 3) + 4 * (gy & 3)) as usize] as f32 + 0.5) / 16.0;
            if intensity > threshold {
                let jitter = hash_kt(gx as f32, gy as f32, (progress * 10.0).floor());
                let a = ((intensity * (0.45 + 0.4 * jitter)) * 180.0).round() as u8;
                let px = card_x + gx * pitch;
                let py = card_y + gy * pitch;
                for dy in 0..cell {
                    for dx in 0..cell {
                        blend_pixel_bgra(canvas, canvas_w, canvas_h, px + dx, py + dy, ar, ag, ab, a);
                    }
                }
            }
        }
    }

    // 2) Rolling 5x7 pixel-matrix digits (`cr`) in the Hero readout zone
    if progress < 0.85 {
        let pct_str = match battery_opt {
            Some(v) => format!("{}%", v),
            None => "--%".to_string(),
        };
        let dig_pitch = (3.0 * scale).round().max(2.0) as i32;
        let dig_cell = (2.0 * scale).round().max(1.0) as i32;
        let base_x = (28.0 * scale).round() as i32;
        let base_y = (78.0 * scale).round() as i32;
        let fade = ((1.0 - progress / 0.85) * 235.0).round() as u8;
        let roll_offset = ((1.0 - ease_out_cubic(progress * 1.2)) * 8.0).round() as i32;

        let mut cursor_x = base_x;
        for (idx, ch) in pct_str.chars().enumerate() {
            let g = glyph_5x7(ch);
            let char_roll = if ch.is_ascii_digit() {
                roll_offset * if idx % 2 == 0 { 1 } else { -1 }
            } else {
                0
            };
            for (ry, row) in g.iter().enumerate() {
                for (rx, bit) in row.bytes().enumerate() {
                    if bit == b'1' {
                        let px = cursor_x + rx as i32 * dig_pitch;
                        let py = base_y + (ry as i32 + char_roll) * dig_pitch;
                        if py >= card_y + 4 && py < card_y + card_h - 8 {
                            for dy in 0..dig_cell {
                                for dx in 0..dig_cell {
                                    blend_pixel_bgra(
                                        canvas,
                                        canvas_w,
                                        canvas_h,
                                        px + dx,
                                        py + dy,
                                        wr,
                                        wg,
                                        wb,
                                        fade,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            cursor_x += 6 * dig_pitch;
        }
    }
}
