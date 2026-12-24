use crate::anchor_pass::{fill_rounded_rect, load_system_font, measure_text_width};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use std::sync::OnceLock;
use tc_anim::anchor::viewport_scale;
use tc_core::project::{SubtitleCue, SubtitleStyle};
use tiny_skia::Pixmap;

fn cached_subtitle_font() -> Option<&'static FontArc> {
    static FONT: OnceLock<Option<FontArc>> = OnceLock::new();
    FONT.get_or_init(load_system_font).as_ref()
}

/// Word-wrap `text` to fit within `max_width` using `measure`, preserving explicit `\n` breaks.
pub fn wrap_subtitle_lines(
    text: &str,
    max_width: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> Vec<String> {
    let limit = max_width.max(1.0);
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = Vec::new();

    for paragraph in normalized.split('\n') {
        let words: Vec<&str> = paragraph.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let mut current = String::new();
        for word in words {
            if current.is_empty() {
                if measure(word) <= limit {
                    current.push_str(word);
                } else {
                    push_broken_word(word, limit, &mut measure, &mut current, &mut lines);
                }
            } else {
                let candidate = format!("{current} {word}");
                if measure(&candidate) <= limit {
                    current = candidate;
                } else {
                    lines.push(std::mem::take(&mut current));
                    if measure(word) <= limit {
                        current.push_str(word);
                    } else {
                        push_broken_word(word, limit, &mut measure, &mut current, &mut lines);
                    }
                }
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }

    lines
}

fn push_broken_word(
    word: &str,
    max_width: f32,
    measure: &mut impl FnMut(&str) -> f32,
    current: &mut String,
    lines: &mut Vec<String>,
) {
    for ch in word.chars() {
        let mut next = current.clone();
        next.push(ch);
        if !current.is_empty() && measure(&next) > max_width {
            lines.push(std::mem::take(current));
        }
        current.push(ch);
    }
}

/// Render the active subtitle cue in screen space with WYSIWYG scaling.
pub fn render_subtitles_pass(
    pixmap: &mut Pixmap,
    cues: &[SubtitleCue],
    style: &SubtitleStyle,
    time_s: f64,
) {
    if !style.enabled || cues.is_empty() {
        return;
    }
    let Some(cue) = cues
        .iter()
        .rfind(|c| time_s >= c.start_s && time_s <= c.end_s && !c.text.trim().is_empty())
    else {
        return;
    };

    let font = cached_subtitle_font();
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let rs = viewport_scale(h as f64) as f32;
    let fs = (style.font_size.clamp(8.0, 120.0) * rs).max(6.0);
    let pad_x = fs * 0.55;
    let pad_y = fs * 0.34;
    let max_text_w = if style.bg_pill {
        (w * 0.84 - pad_x * 2.0).max(fs * 2.0)
    } else {
        (w * 0.84).max(fs * 2.0)
    };

    let lines = wrap_subtitle_lines(&cue.text, max_text_w, |s| measure_text_width(font, s, fs));
    if lines.is_empty() {
        return;
    }

    let max_line_w = lines
        .iter()
        .map(|l| measure_text_width(font, l, fs))
        .fold(0.0_f32, f32::max);
    let line_h = fs * 1.24;
    let total_text_h = lines.len() as f32 * line_h;
    let box_w = (max_line_w + pad_x * 2.0).min(w * 0.96);
    let box_h = total_text_h + pad_y * 2.0;

    let margin_pct = style.bottom_margin_pct.clamp(0.04, 0.45);
    let anchor_bottom_y = h * (1.0 - margin_pct);
    let box_x = (w - box_w) * 0.5;
    let box_y = (anchor_bottom_y - box_h).max(pad_y * 0.5);

    if style.bg_pill && style.bg_color[3] > 0 {
        let radius = (fs * 0.32).clamp(4.0, box_h * 0.45);
        fill_rounded_rect(pixmap, box_x, box_y, box_w, box_h, radius, style.bg_color);
    }

    let Some(font) = font else {
        return;
    };
    let scaled = font.as_scaled(PxScale::from(fs));
    let ascent = scaled.ascent();
    let descent = scaled.descent();
    let cap_center_offset = (line_h + ascent + descent) * 0.5;
    let stroke_radius = (style.stroke_width.max(0.0) * 0.5 * rs).clamp(0.0, 20.0);

    for (idx, line) in lines.iter().enumerate() {
        let line_top = box_y + pad_y + idx as f32 * line_h;
        let baseline_y = line_top + cap_center_offset;
        draw_text_stroked_centered(
            pixmap,
            font,
            line,
            w * 0.5,
            baseline_y,
            fs,
            style.color,
            style.stroke_color,
            stroke_radius,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_stroked_centered(
    pixmap: &mut Pixmap,
    font: &FontArc,
    text: &str,
    center_x: f32,
    baseline_y: f32,
    font_size: f32,
    fill_color: [u8; 4],
    stroke_color: [u8; 4],
    stroke_radius: f32,
) {
    if text.is_empty() || (fill_color[3] == 0 && stroke_color[3] == 0) {
        return;
    }

    let scale = PxScale::from(font_size);
    let scaled = font.as_scaled(scale);
    let total_w: f32 = text
        .chars()
        .map(|ch| scaled.h_advance(scaled.glyph_id(ch)))
        .sum();
    let mut x = center_x - total_w * 0.5;

    let mut glyphs = Vec::with_capacity(text.len());
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;

    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        let glyph = gid.with_scale_and_position(scale, ab_glyph::point(x, baseline_y));
        x += scaled.h_advance(gid);
        if let Some(outlined) = font.outline_glyph(glyph) {
            let b = outlined.px_bounds();
            min_x = min_x.min(b.min.x.floor() as i32);
            min_y = min_y.min(b.min.y.floor() as i32);
            max_x = max_x.max(b.max.x.ceil() as i32);
            max_y = max_y.max(b.max.y.ceil() as i32);
            glyphs.push(outlined);
        }
    }
    if glyphs.is_empty() {
        return;
    }

    let r_i = if stroke_color[3] > 0 && stroke_radius > 0.1 {
        stroke_radius.ceil() as i32
    } else {
        0
    };
    let pm_w = pixmap.width() as i32;
    let pm_h = pixmap.height() as i32;

    let bx0 = (min_x - r_i).max(0);
    let by0 = (min_y - r_i).max(0);
    let bx1 = (max_x + r_i).min(pm_w);
    let by1 = (max_y + r_i).min(pm_h);
    if bx1 <= bx0 || by1 <= by0 {
        return;
    }

    let bw = (bx1 - bx0) as usize;
    let bh = (by1 - by0) as usize;
    let mut fill_mask = vec![0.0_f32; bw * bh];

    for outlined in &glyphs {
        let b = outlined.px_bounds();
        outlined.draw(|gx, gy, cov| {
            let px = b.min.x as i32 + gx as i32;
            let py = b.min.y as i32 + gy as i32;
            if px < bx0 || py < by0 || px >= bx1 || py >= by1 {
                return;
            }
            let idx = (py - by0) as usize * bw + (px - bx0) as usize;
            if cov > fill_mask[idx] {
                fill_mask[idx] = cov;
            }
        });
    }

    let fill_a_mul = fill_color[3] as f32 / 255.0;
    let stroke_a_mul = stroke_color[3] as f32 / 255.0;
    let mut stroke_offsets = Vec::new();
    if r_i > 0 {
        let r_sq = (stroke_radius + 0.35) * (stroke_radius + 0.35);
        for dy in -r_i..=r_i {
            for dx in -r_i..=r_i {
                if (dx * dx + dy * dy) as f32 <= r_sq {
                    stroke_offsets.push((dx, dy));
                }
            }
        }
    }

    let data = pixmap.data_mut();
    for ly in 0..bh {
        let py = by0 + ly as i32;
        for lx in 0..bw {
            let px = bx0 + lx as i32;
            let m_idx = ly * bw + lx;
            let mut s_cov = 0.0_f32;
            if !stroke_offsets.is_empty() {
                let mut best = fill_mask[m_idx];
                if best < 1.0 {
                    for &(dx, dy) in &stroke_offsets {
                        let sx = lx as i32 + dx;
                        let sy = ly as i32 + dy;
                        if sx >= 0 && sy >= 0 && sx < bw as i32 && sy < bh as i32 {
                            let v = fill_mask[sy as usize * bw + sx as usize];
                            if v > best {
                                best = v;
                                if best >= 1.0 {
                                    break;
                                }
                            }
                        }
                    }
                }
                s_cov = best;
            }
            let f_cov = fill_mask[m_idx];
            if s_cov <= 0.001 && f_cov <= 0.001 {
                continue;
            }

            let idx = ((py * pm_w + px) * 4) as usize;
            let mut r = data[idx] as f32;
            let mut g = data[idx + 1] as f32;
            let mut b = data[idx + 2] as f32;

            if s_cov > 0.001 && stroke_a_mul > 0.0 {
                let a = (s_cov * stroke_a_mul).clamp(0.0, 1.0);
                let inv = 1.0 - a;
                r = r * inv + stroke_color[0] as f32 * a;
                g = g * inv + stroke_color[1] as f32 * a;
                b = b * inv + stroke_color[2] as f32 * a;
            }
            if f_cov > 0.001 && fill_a_mul > 0.0 {
                let a = (f_cov * fill_a_mul).clamp(0.0, 1.0);
                let inv = 1.0 - a;
                r = r * inv + fill_color[0] as f32 * a;
                g = g * inv + fill_color[1] as f32 * a;
                b = b * inv + fill_color[2] as f32 * a;
            }

            data[idx] = r.clamp(0.0, 255.0) as u8;
            data[idx + 1] = g.clamp(0.0, 255.0) as u8;
            data[idx + 2] = b.clamp(0.0, 255.0) as u8;
            data[idx + 3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_subtitle_lines_respects_max_width_and_explicit_newlines() {
        // Monospace-like measure: 10px per character
        let text = "One two three four five\nSecond line stays separate and wraps nicely";
        let lines = wrap_subtitle_lines(text, 120.0, |s| s.chars().count() as f32 * 10.0);
        assert_eq!(
            lines,
            vec![
                "One two",
                "three four",
                "five",
                "Second line",
                "stays",
                "separate and",
                "wraps nicely",
            ]
        );
        for line in &lines {
            assert!(
                line.chars().count() as f32 * 10.0 <= 120.0,
                "line exceeded max width: '{line}'"
            );
        }

        // Single over-wide word splits safely inside max width
        let broken = wrap_subtitle_lines("ABCDEFGHIJK", 40.0, |s| s.chars().count() as f32 * 10.0);
        assert_eq!(broken, vec!["ABCD", "EFGH", "IJK"]);
    }

    #[test]
    fn render_subtitles_pass_draws_pill_when_enabled_and_skips_when_disabled() {
        let cues = vec![SubtitleCue::new(1.0, 4.0, "Hello TerraCraft")];
        let style = SubtitleStyle::default();

        // Out of range -> untouched
        let mut pm_empty = Pixmap::new(360, 640).unwrap();
        render_subtitles_pass(&mut pm_empty, &cues, &style, 0.5);
        assert!(pm_empty.data().iter().all(|&b| b == 0));

        // Disabled -> untouched
        let mut disabled = style.clone();
        disabled.enabled = false;
        let mut pm_off = Pixmap::new(360, 640).unwrap();
        render_subtitles_pass(&mut pm_off, &cues, &disabled, 2.0);
        assert!(pm_off.data().iter().all(|&b| b == 0));

        // Active -> paints pixels in lower safe zone
        let mut pm_on = Pixmap::new(360, 640).unwrap();
        render_subtitles_pass(&mut pm_on, &cues, &style, 2.0);
        let painted = pm_on.data().chunks_exact(4).filter(|px| px[3] > 0).count();
        assert!(painted > 100, "expected subtitle pixels painted, got {painted}");
    }
}
