use crate::anchor_pass::AnchorAssets;
use image::RgbaImage;
use rayon::prelude::*;
use tc_core::project::{PostFxSettings, WatermarkCorner};
use tiny_skia::Pixmap;

/// Apply radial vignette and per-pixel animated film grain (skipped when `draft == true`).
pub fn render_vignette_and_grain_pass(
    pixmap: &mut Pixmap,
    fx: &PostFxSettings,
    frame_seed: u32,
    draft: bool,
) {
    if draft {
        return;
    }
    let vig = fx.vignette.clamp(0.0, 1.0);
    let grain = fx.film_grain.clamp(0.0, 0.25);
    if vig <= 1e-4 && grain <= 1e-4 {
        return;
    }

    let w = pixmap.width();
    let h = pixmap.height();
    if w == 0 || h == 0 {
        return;
    }
    let inv_w = 1.0 / w as f32;
    let inv_h = 1.0 / h as f32;
    let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;
    let grain_amp = grain * 0.28 * 255.0;
    let seed_mix = frame_seed.wrapping_mul(0xC2B2_AE35);
    let row_bytes = (w * 4) as usize;
    let data = pixmap.data_mut();

    data.par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(py_usize, row)| {
            let py = py_usize as u32;
            let ny = ((py as f32 + 0.5) * inv_h - 0.5) * 2.0;
            let ny2 = ny * ny;
            let py_mix = py.wrapping_mul(0x85EB_CA77) ^ seed_mix;

            for px in 0..w {
                let vig_mul = if vig > 1e-4 {
                    let nx = ((px as f32 + 0.5) * inv_w - 0.5) * 2.0;
                    let r = (nx * nx + ny2).sqrt() * inv_sqrt2;
                    let edge = ((r - 0.25) / 0.75).clamp(0.0, 1.0);
                    let smooth = edge * edge * (3.0 - 2.0 * edge);
                    1.0 - vig * smooth * 0.85
                } else {
                    1.0
                };

                let delta = if grain > 1e-4 {
                    let mut hash = px.wrapping_mul(0x9E37_79B1) ^ py_mix;
                    hash ^= hash >> 15;
                    hash = hash.wrapping_mul(0x2C1B_3C6D);
                    hash ^= hash >> 12;
                    let n = (hash & 0xFFFF) as f32 / 32767.5 - 1.0;
                    n * grain_amp
                } else {
                    0.0
                };

                let idx = (px * 4) as usize;
                row[idx] = (row[idx] as f32 * vig_mul + delta)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                row[idx + 1] = (row[idx + 1] as f32 * vig_mul + delta)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                row[idx + 2] = (row[idx + 2] as f32 * vig_mul + delta)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        });
}

/// Composite the optional watermark/logo image in the configured corner (runs in both Draft and Final).
pub fn render_watermark_pass(
    pixmap: &mut Pixmap,
    fx: &PostFxSettings,
    assets: &mut AnchorAssets,
) {
    let Some(ref path) = fx.watermark_path else {
        return;
    };
    let opacity = fx.watermark_opacity.clamp(0.0, 1.0);
    if opacity <= 0.001 {
        return;
    }
    let Some(img) = assets.load_image(path) else {
        return;
    };
    blit_watermark(pixmap, &img, fx.watermark_corner, fx.watermark_scale, opacity);
}

/// Run the full screen-space post-FX pass: vignette + film grain (when `!draft`) then watermark.
pub fn render_postfx_pass(
    pixmap: &mut Pixmap,
    fx: &PostFxSettings,
    frame_seed: u32,
    draft: bool,
    assets: &mut AnchorAssets,
) {
    render_vignette_and_grain_pass(pixmap, fx, frame_seed, draft);
    render_watermark_pass(pixmap, fx, assets);
}

fn blit_watermark(
    dst: &mut Pixmap,
    src: &RgbaImage,
    corner: WatermarkCorner,
    scale_frac: f32,
    opacity: f32,
) {
    let sw = src.width();
    let sh = src.height();
    let w = dst.width();
    let h = dst.height();
    if sw == 0 || sh == 0 || w == 0 || h == 0 {
        return;
    }

    let short_edge = w.min(h) as f32;
    let target_long = (scale_frac.clamp(0.04, 0.35) * short_edge).max(1.0);
    let max_src = sw.max(sh) as f32;
    let scale = target_long / max_src;
    let dw = (sw as f32 * scale).max(1.0);
    let dh = (sh as f32 * scale).max(1.0);
    let margin = short_edge * 0.03;

    let (x_pos, y_pos) = match corner {
        WatermarkCorner::TopLeft => (margin, margin),
        WatermarkCorner::TopRight => (w as f32 - margin - dw, margin),
        WatermarkCorner::BottomLeft => (margin, h as f32 - margin - dh),
        WatermarkCorner::BottomRight => (w as f32 - margin - dw, h as f32 - margin - dh),
    };

    let x0 = x_pos.floor().max(0.0) as u32;
    let y0 = y_pos.floor().max(0.0) as u32;
    let x1 = (x_pos + dw).ceil().min(w as f32) as u32;
    let y1 = (y_pos + dh).ceil().min(h as f32) as u32;

    let data = dst.data_mut();
    for py in y0..y1 {
        let v = ((py as f32 + 0.5 - y_pos) / dh) * sh as f32 - 0.5;
        let v_clamped = v.clamp(0.0, (sh - 1) as f32);
        let sy0 = v_clamped.floor() as u32;
        let sy1 = (sy0 + 1).min(sh - 1);
        let ty = v_clamped - sy0 as f32;

        for px in x0..x1 {
            let u = ((px as f32 + 0.5 - x_pos) / dw) * sw as f32 - 0.5;
            let u_clamped = u.clamp(0.0, (sw - 1) as f32);
            let sx0 = u_clamped.floor() as u32;
            let sx1 = (sx0 + 1).min(sw - 1);
            let tx = u_clamped - sx0 as f32;

            let p00 = src.get_pixel(sx0, sy0).0;
            let p10 = src.get_pixel(sx1, sy0).0;
            let p01 = src.get_pixel(sx0, sy1).0;
            let p11 = src.get_pixel(sx1, sy1).0;

            let mut rgba = [0.0_f32; 4];
            for c in 0..4 {
                let top = p00[c] as f32 + (p10[c] as f32 - p00[c] as f32) * tx;
                let bot = p01[c] as f32 + (p11[c] as f32 - p01[c] as f32) * tx;
                rgba[c] = top + (bot - top) * ty;
            }
            let a = (rgba[3] / 255.0) * opacity;
            if a <= 0.001 {
                continue;
            }
            let inv = 1.0 - a;
            let idx = ((py * w + px) * 4) as usize;
            data[idx] = (data[idx] as f32 * inv + rgba[0] * a)
                .round()
                .clamp(0.0, 255.0) as u8;
            data[idx + 1] = (data[idx + 1] as f32 * inv + rgba[1] * a)
                .round()
                .clamp(0.0, 255.0) as u8;
            data[idx + 2] = (data[idx + 2] as f32 * inv + rgba[2] * a)
                .round()
                .clamp(0.0, 255.0) as u8;
            data[idx + 3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_gray_pixmap(w: u32, h: u32, v: u8) -> Pixmap {
        let mut pm = Pixmap::new(w, h).unwrap();
        for px in pm.data_mut().chunks_exact_mut(4) {
            px[0] = v;
            px[1] = v;
            px[2] = v;
            px[3] = 255;
        }
        pm
    }

    #[test]
    fn vignette_darkens_corners_more_than_center_and_skips_in_draft() {
        let fx = PostFxSettings {
            vignette: 0.85,
            film_grain: 0.0,
            ..Default::default()
        };
        let mut assets = AnchorAssets::new();

        let mut pm_final = solid_gray_pixmap(120, 120, 200);
        render_postfx_pass(&mut pm_final, &fx, 7, false, &mut assets);
        let center_idx = ((60 * 120 + 60) * 4) as usize;
        let corner_idx = 0usize;
        assert_eq!(pm_final.data()[center_idx], 200);
        assert!(
            pm_final.data()[corner_idx] < pm_final.data()[center_idx],
            "corner {} should be darker than center {}",
            pm_final.data()[corner_idx],
            pm_final.data()[center_idx]
        );

        let mut pm_draft = solid_gray_pixmap(120, 120, 200);
        render_postfx_pass(&mut pm_draft, &fx, 7, true, &mut assets);
        assert_eq!(pm_draft.data()[corner_idx], 200);
        assert_eq!(pm_draft.data()[center_idx], 200);
    }

    #[test]
    fn film_grain_varies_with_seed_and_skips_in_draft() {
        let fx = PostFxSettings {
            vignette: 0.0,
            film_grain: 0.2,
            ..Default::default()
        };
        let mut assets = AnchorAssets::new();

        let mut pm_a = solid_gray_pixmap(64, 64, 128);
        let mut pm_b = solid_gray_pixmap(64, 64, 128);
        let mut pm_draft = solid_gray_pixmap(64, 64, 128);

        render_postfx_pass(&mut pm_a, &fx, 1, false, &mut assets);
        render_postfx_pass(&mut pm_b, &fx, 2, false, &mut assets);
        render_postfx_pass(&mut pm_draft, &fx, 1, true, &mut assets);

        assert_ne!(pm_a.data(), pm_b.data());
        assert_ne!(pm_a.data(), pm_draft.data());
        assert!(pm_draft.data().chunks_exact(4).all(|px| px[0] == 128));
    }

    #[test]
    fn watermark_blends_in_configured_corner() {
        let mut tmp = std::env::temp_dir();
        tmp.push(format!("tc_fx_watermark_test_{}.png", std::process::id()));
        let mut img = RgbaImage::new(20, 10);
        for p in img.pixels_mut() {
            *p = image::Rgba([255, 0, 0, 255]);
        }
        img.save(&tmp).unwrap();

        let fx = PostFxSettings {
            watermark_path: Some(tmp.clone()),
            watermark_corner: WatermarkCorner::BottomLeft,
            watermark_scale: 0.2,
            watermark_opacity: 1.0,
            ..Default::default()
        };
        let mut assets = AnchorAssets::new();
        let mut pm = solid_gray_pixmap(100, 100, 0);
        render_postfx_pass(&mut pm, &fx, 0, true, &mut assets);

        // Bottom-left margin is 3px; target_long = 20px, height = 10px => y in [87, 97], x in [3, 23]
        let bl_idx = ((92 * 100 + 10) * 4) as usize;
        let tr_idx = ((10 * 100 + 90) * 4) as usize;
        assert!(pm.data()[bl_idx] > 200, "watermark should paint bottom-left");
        assert_eq!(pm.data()[tr_idx], 0, "top-right should stay untouched");

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn parallel_postfx_pass_is_deterministic_across_runs_and_odd_dims() {
        let fx = PostFxSettings {
            vignette: 0.65,
            film_grain: 0.14,
            ..Default::default()
        };
        let mut assets = AnchorAssets::new();
        let mut pm_a = solid_gray_pixmap(131, 97, 160);
        let mut pm_b = solid_gray_pixmap(131, 97, 160);
        render_postfx_pass(&mut pm_a, &fx, 42, false, &mut assets);
        render_postfx_pass(&mut pm_b, &fx, 42, false, &mut assets);
        assert_eq!(pm_a.data(), pm_b.data());
        // Corner pixel should be darkened by vignette relative to center neighborhood.
        assert!(pm_a.data()[0] < 140);
    }
}
