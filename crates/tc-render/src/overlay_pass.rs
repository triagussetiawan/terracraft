use crate::anchor_pass::{draw_text_aligned, fill_rounded_rect, measure_text_width, stroke_rounded_rect, AnchorAssets};
use crate::fonts::bundled_font;
use crate::vector_pass::{blit_cover_fit_masked, resolve_overlay_image};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use tc_anim::anchor::{evaluate_layer_entrance, evaluate_layer_motion, slice_typewriter_text, viewport_scale};
use tc_core::project::{EntranceAnim, LayerKind, Overlay2DPreset, Overlay2DStyle, Scene};
use tc_tiles::flags::FlagCache;
use tiny_skia::{FillRule, Mask, PathBuilder, Pixmap, Rect, Transform};

fn rounded_rect_mask_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.clamp(0.0, w.min(h) * 0.5);
    let k = r * 0.5522848;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn wrap_lines(font: &FontArc, text: &str, font_size: f32, max_width: f32) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let scale = PxScale::from(font_size);
    let scaled = font.as_scaled(scale);
    let measure = |s: &str| -> f32 {
        s.chars().map(|ch| scaled.h_advance(scaled.glyph_id(ch))).sum()
    };

    let mut lines = Vec::new();
    for raw_line in text.lines() {
        let words: Vec<&str> = raw_line.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let mut cur = String::new();
        for word in words {
            let candidate = if cur.is_empty() {
                word.to_string()
            } else {
                format!("{cur} {word}")
            };
            if cur.is_empty() || measure(&candidate) <= max_width {
                cur = candidate;
            } else {
                lines.push(cur);
                cur = word.to_string();
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    lines
}

/// Renders screen-space 2D timeline overlays (`ChapterTitle`, `PhotoFrame`, `FactBox`)
/// after vignette/grain and before subtitles.
pub fn render_overlay2d_layers(
    pixmap: &mut Pixmap,
    scene: &Scene,
    time_s: f64,
    assets: &mut AnchorAssets,
    flags: Option<&FlagCache>,
    rt: Option<&tokio::runtime::Handle>,
) {
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let rs = viewport_scale(h as f64) as f32;

    for layer in &scene.layers {
        if !scene.is_layer_effectively_visible(layer) || time_s < layer.in_s || time_s > layer.out_s
        {
            continue;
        }
        let LayerKind::Overlay2D {
            title,
            subtitle,
            x_pct,
            y_pct,
            width_pct,
            style,
        } = &layer.kind
        else {
            continue;
        };

        let (opacity_mul, pop_scale) = evaluate_layer_entrance(
            layer.in_s,
            layer.out_s,
            layer.fade_in_s,
            layer.fade_out_s,
            layer.pop_in_s,
            time_s,
        );
        if opacity_mul <= 0.001 || pop_scale <= 0.01 {
            continue;
        }
        let motion = evaluate_layer_motion(layer, time_s, rs);
        let eff_opacity = (opacity_mul * motion.pulse_mul).clamp(0.0, 1.0);
        if eff_opacity <= 0.001 {
            continue;
        }

        let is_typewriter = layer.entrance_anim == EntranceAnim::Typewriter;
        let (shown_title, shown_sub) = if is_typewriter {
            let t_len = title.chars().count();
            let s_len = subtitle.chars().count();
            let total = t_len + s_len;
            if total == 0 {
                ("", "")
            } else {
                let keep = ((total as f32) * motion.char_frac.clamp(0.0, 1.0)).round() as usize;
                let t_frac = if t_len > 0 {
                    (keep.min(t_len) as f32) / (t_len as f32)
                } else {
                    1.0
                };
                let s_frac = if s_len > 0 {
                    (keep.saturating_sub(t_len).min(s_len) as f32) / (s_len as f32)
                } else {
                    1.0
                };
                (
                    slice_typewriter_text(title, t_frac),
                    slice_typewriter_text(subtitle, s_frac),
                )
            }
        } else {
            (title.as_str(), subtitle.as_str())
        };

        let cx = x_pct.clamp(0.0, 1.0) * w + motion.offset_px[0];
        let cy = y_pct.clamp(0.0, 1.0) * h + motion.offset_px[1];
        let box_w = (width_pct.clamp(0.08, 0.95) * w * pop_scale).max(40.0 * rs);
        let s = rs * pop_scale;
        draw_overlay2d_card(
            pixmap,
            bundled_font(style.font_family),
            cx,
            cy,
            box_w,
            shown_title,
            shown_sub,
            style,
            s,
            eff_opacity,
            assets,
            flags,
            rt,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_overlay2d_card(
    pixmap: &mut Pixmap,
    font: &FontArc,
    cx: f32,
    cy: f32,
    box_w: f32,
    title: &str,
    subtitle: &str,
    style: &Overlay2DStyle,
    s: f32,
    opacity: f32,
    assets: &mut AnchorAssets,
    flags: Option<&FlagCache>,
    rt: Option<&tokio::runtime::Handle>,
) {
    let mod_a = |c: [u8; 4], mul: f32| -> [u8; 4] {
        [
            c[0],
            c[1],
            c[2],
            (c[3] as f32 * opacity * mul).clamp(0.0, 255.0) as u8,
        ]
    };
    let bg = mod_a(style.bg_color, 1.0);
    let accent = mod_a(style.accent_color, 1.0);
    let text_col = mod_a(style.text_color, 1.0);
    let sub_col = mod_a(style.text_color, 0.82);

    match style.preset {
        Overlay2DPreset::ChapterTitle => {
            let fs = (style.font_size * 1.35 * s).max(10.0);
            let sub_fs = (style.font_size * 0.68 * s).max(7.0);
            let pad_x = fs * 0.85;
            let pad_y = fs * 0.52;
            let inner_w = (box_w - pad_x * 2.0).max(fs * 2.0);
            let title_lines = wrap_lines(font, title, fs, inner_w);
            let sub_lines = wrap_lines(font, subtitle, sub_fs, inner_w);
            let bar_h = (3.5 * s).max(2.0);
            let bar_gap = fs * 0.34;
            let title_h = title_lines.len() as f32 * fs * 1.15;
            let sub_h = if sub_lines.is_empty() {
                0.0
            } else {
                bar_gap + sub_lines.len() as f32 * sub_fs * 1.2
            };
            let card_h = pad_y * 2.0 + title_h + bar_gap + bar_h + sub_h;
            let card_x = cx - box_w * 0.5;
            let card_y = cy - card_h * 0.5;
            let radius = (8.0 * s).clamp(2.0, card_h * 0.25);

            if bg[3] > 0 {
                fill_rounded_rect(pixmap, card_x, card_y, box_w, card_h, radius, bg);
                stroke_rounded_rect(
                    pixmap,
                    card_x,
                    card_y,
                    box_w,
                    card_h,
                    radius,
                    (1.2 * s).max(0.8),
                    mod_a(style.accent_color, 0.38),
                );
            }

            let mut cur_y = card_y + pad_y;
            for line in &title_lines {
                draw_text_aligned(
                    pixmap,
                    font,
                    line,
                    cx,
                    cur_y + fs * 0.86,
                    fs,
                    text_col,
                    true,
                );
                cur_y += fs * 1.15;
            }

            let bar_w = (inner_w * 0.48).clamp(32.0 * s, inner_w);
            fill_rounded_rect(
                pixmap,
                cx - bar_w * 0.5,
                cur_y + bar_gap * 0.45,
                bar_w,
                bar_h,
                bar_h * 0.5,
                accent,
            );
            cur_y += bar_gap + bar_h;

            for line in &sub_lines {
                draw_text_aligned(
                    pixmap,
                    font,
                    line,
                    cx,
                    cur_y + sub_fs * 0.86,
                    sub_fs,
                    sub_col,
                    true,
                );
                cur_y += sub_fs * 1.2;
            }
        }
        Overlay2DPreset::PhotoFrame => {
            let fs = (style.font_size * 0.78 * s).max(8.0);
            let sub_fs = (style.font_size * 0.56 * s).max(6.5);
            let border = (10.0 * s).max(4.0);
            let inner_w = (box_w - border * 2.0).max(24.0 * s);
            let img_h = (inner_w * 0.625).max(18.0 * s);
            let has_caption = !title.trim().is_empty() || !subtitle.trim().is_empty();
            let caption_pad_top = if has_caption { fs * 0.52 } else { 0.0 };
            let title_h = if title.trim().is_empty() { 0.0 } else { fs * 1.15 };
            let sub_h = if subtitle.trim().is_empty() {
                0.0
            } else {
                sub_fs * 1.25
            };
            let caption_h = caption_pad_top + title_h + sub_h;
            let card_h = border * 2.0 + img_h + caption_h;
            let card_x = cx - box_w * 0.5;
            let card_y = cy - card_h * 0.5;
            let radius = (6.0 * s).clamp(2.0, 20.0 * s);

            // Soft archival drop shadow
            fill_rounded_rect(
                pixmap,
                card_x + 4.0 * s,
                card_y + 7.0 * s,
                box_w,
                card_h,
                radius,
                [0, 0, 0, (110.0 * opacity).clamp(0.0, 255.0) as u8],
            );
            // Outer mat frame
            fill_rounded_rect(pixmap, card_x, card_y, box_w, card_h, radius, bg);
            stroke_rounded_rect(
                pixmap,
                card_x,
                card_y,
                box_w,
                card_h,
                radius,
                (1.4 * s).max(0.8),
                mod_a(style.accent_color, 0.55),
            );

            let img_x = card_x + border;
            let img_y = card_y + border;
            let img_r = (3.0 * s).clamp(1.0, 10.0 * s);
            let loaded = resolve_overlay_image(
                style.image_path.as_deref(),
                style.flag_code.as_deref(),
                assets,
                flags,
                rt,
            );
            if let Some(img) = loaded {
                if let (Some(clip), Some(bounds), Some(mut mask)) = (
                    rounded_rect_mask_path(img_x, img_y, inner_w, img_h, img_r),
                    Rect::from_xywh(img_x, img_y, inner_w, img_h),
                    Mask::new(pixmap.width(), pixmap.height()),
                ) {
                    mask.fill_path(&clip, FillRule::Winding, true, Transform::identity());
                    blit_cover_fit_masked(
                        pixmap,
                        &img,
                        bounds,
                        &mask,
                        opacity,
                        1.0,
                        [0.0, 0.0],
                        true,
                        tc_core::project::BlendModeKind::Normal,
                    );
                }
            } else {
                fill_rounded_rect(
                    pixmap,
                    img_x,
                    img_y,
                    inner_w,
                    img_h,
                    img_r,
                    mod_a(style.accent_color, 0.16),
                );
                stroke_rounded_rect(
                    pixmap,
                    img_x,
                    img_y,
                    inner_w,
                    img_h,
                    img_r,
                    (1.2 * s).max(0.8),
                    mod_a(style.accent_color, 0.45),
                );
                let label = style
                    .flag_code
                    .as_deref()
                    .filter(|c| !c.trim().is_empty())
                    .map(|c| c.trim().to_ascii_uppercase())
                    .unwrap_or_else(|| "PHOTO".into());
                let p_fs = (img_h * 0.16).clamp(9.0, 28.0 * s);
                draw_text_aligned(
                    pixmap,
                    font,
                    &label,
                    img_x + inner_w * 0.5,
                    img_y + img_h * 0.5 + p_fs * 0.34,
                    p_fs,
                    accent,
                    true,
                );
            }

            if has_caption {
                let mut cur_y = img_y + img_h + caption_pad_top;
                if !title.trim().is_empty() {
                    draw_text_aligned(
                        pixmap,
                        font,
                        title,
                        cx,
                        cur_y + fs * 0.84,
                        fs,
                        text_col,
                        true,
                    );
                    cur_y += title_h;
                }
                if !subtitle.trim().is_empty() {
                    draw_text_aligned(
                        pixmap,
                        font,
                        subtitle,
                        cx,
                        cur_y + sub_fs * 0.86,
                        sub_fs,
                        sub_col,
                        true,
                    );
                }
            }
        }
        Overlay2DPreset::FactBox => {
            let fs = (style.font_size * 0.88 * s).max(8.0);
            let sub_fs = (style.font_size * 0.64 * s).max(6.5);
            let bar_w = (4.5 * s).max(2.5);
            let pad_x = fs * 0.75;
            let pad_y = fs * 0.54;
            let inner_w = (box_w - bar_w - pad_x * 2.0).max(fs * 2.0);
            let title_lines = wrap_lines(font, title, fs, inner_w);
            let sub_lines = wrap_lines(font, subtitle, sub_fs, inner_w);
            let gap = if !title_lines.is_empty() && !sub_lines.is_empty() {
                fs * 0.28
            } else {
                0.0
            };
            let title_h = title_lines.len() as f32 * fs * 1.15;
            let sub_h = sub_lines.len() as f32 * sub_fs * 1.24;
            let max_line_w = title_lines
                .iter()
                .map(|l| measure_text_width(font, l, fs))
                .chain(sub_lines.iter().map(|l| measure_text_width(font, l, sub_fs)))
                .fold(0.0_f32, f32::max);
            let card_w = (max_line_w + bar_w + pad_x * 2.0).max(box_w * 0.5).min(box_w);
            let card_h = pad_y * 2.0 + title_h + gap + sub_h;
            let card_x = cx - card_w * 0.5;
            let card_y = cy - card_h * 0.5;
            let radius = (6.0 * s).clamp(2.0, card_h * 0.24);

            fill_rounded_rect(pixmap, card_x, card_y, card_w, card_h, radius, bg);
            stroke_rounded_rect(
                pixmap,
                card_x,
                card_y,
                card_w,
                card_h,
                radius,
                (1.1 * s).max(0.75),
                mod_a(style.accent_color, 0.36),
            );
            fill_rounded_rect(
                pixmap,
                card_x,
                card_y + radius * 0.3,
                bar_w,
                (card_h - radius * 0.6).max(2.0),
                bar_w * 0.45,
                accent,
            );

            let tx_left = card_x + bar_w + pad_x;
            let mut cur_y = card_y + pad_y;
            for line in &title_lines {
                draw_text_aligned(
                    pixmap,
                    font,
                    line,
                    tx_left,
                    cur_y + fs * 0.84,
                    fs,
                    accent,
                    false,
                );
                cur_y += fs * 1.15;
            }
            cur_y += gap;
            for line in &sub_lines {
                draw_text_aligned(
                    pixmap,
                    font,
                    line,
                    tx_left,
                    cur_y + sub_fs * 0.84,
                    sub_fs,
                    text_col,
                    false,
                );
                cur_y += sub_fs * 1.24;
            }
        }
    }
}
