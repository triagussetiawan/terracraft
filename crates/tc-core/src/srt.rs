use crate::project::SubtitleCue;
use std::cmp::Ordering;
use uuid::Uuid;

/// Parse an SRT subtitle document into chronologically sorted `SubtitleCue`s.
/// Handles UTF-8 BOM, CRLF/LF newlines, comma and dot fractional seconds,
/// multi-line text, and simple HTML formatting tags; skips malformed blocks.
pub fn parse_srt(input: &str) -> Vec<SubtitleCue> {
    let cleaned = input.strip_prefix('\u{feff}').unwrap_or(input);
    let normalized = cleaned.replace("\r\n", "\n").replace('\r', "\n");

    let mut cues = Vec::new();
    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block.lines().collect();
        let Some((ts_idx, (start_s, end_s))) = find_timestamp_line(&lines) else {
            continue;
        };
        if end_s <= start_s {
            continue;
        }
        let body_lines: Vec<String> = lines[ts_idx + 1..]
            .iter()
            .map(|l| strip_simple_html_tags(l).trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        if body_lines.is_empty() {
            continue;
        }
        cues.push(SubtitleCue {
            id: Uuid::new_v4().to_string(),
            start_s,
            end_s,
            text: body_lines.join("\n"),
        });
    }

    cues.sort_by(|a, b| {
        a.start_s
            .partial_cmp(&b.start_s)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.end_s.partial_cmp(&b.end_s).unwrap_or(Ordering::Equal))
    });
    cues
}

fn find_timestamp_line(lines: &[&str]) -> Option<(usize, (f64, f64))> {
    for (idx, raw_line) in lines.iter().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(range) = parse_timestamp_range(line) {
            return Some((idx, range));
        }
        // Only allow a numeric index line immediately before the timestamp line.
        if idx == 0 && line.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        return None;
    }
    None
}

fn parse_timestamp_range(line: &str) -> Option<(f64, f64)> {
    let (left, right) = line.split_once("-->")?;
    let start_token = left.split_whitespace().next()?;
    let end_token = right.split_whitespace().next()?;
    let start_s = parse_srt_timestamp(start_token)?;
    let end_s = parse_srt_timestamp(end_token)?;
    Some((start_s, end_s))
}

fn parse_srt_timestamp(token: &str) -> Option<f64> {
    let (hms, frac_opt) = if let Some((l, r)) = token.split_once(',') {
        (l, Some(r))
    } else if let Some((l, r)) = token.split_once('.') {
        (l, Some(r))
    } else {
        (token, None)
    };

    let mut parts = hms.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || h < 0.0 || m < 0.0 || m >= 60.0 || s < 0.0 || s >= 60.0 {
        return None;
    }

    let frac_s = if let Some(frac) = frac_opt {
        if frac.is_empty() || !frac.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let val: f64 = frac.parse().ok()?;
        let denom = 10_f64.powi(frac.len().min(9) as i32);
        val / denom
    } else {
        0.0
    };

    Some(h * 3600.0 + m * 60.0 + s + frac_s)
}

fn strip_simple_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '<' {
            if let Some(&next) = chars.get(i + 1) {
                if next.is_ascii_alphabetic() || next == '/' {
                    if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '>') {
                        i += rel_end + 2;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_srt_handles_bom_crlf_delimiters_multiline_html_malformed_and_sorting() {
        let sample = concat!(
            "\u{feff}",
            "2\r\n",
            "00:01:02,500 --> 00:01:05,250\r\n",
            "<i>Second cue</i>\r\n",
            "Line two\r\n",
            "\r\n",
            "bad block without timestamp\r\n",
            "still bad\r\n",
            "\r\n",
            "99\r\n",
            "00:00:10,000 --> 00:00:08,000\r\n",
            "Reversed range skipped\r\n",
            "\r\n",
            "100\r\n",
            "00:00:05.000 --> 00:00:07.500\r\n",
            "<b>First</b> <font color=\"#fff\">cue</font>\r\n",
            "\r\n",
            "101\r\n",
            "00:00:09,000 --> 00:00:11,000\r\n",
            "   <i></i>   \r\n",
            "\r\n",
            "3\r\n",
            "00:00:08,100 --> 00:00:09.900\r\n",
            "Ratio 1 < 2 kept\r\n"
        );

        let cues = parse_srt(sample);
        assert_eq!(cues.len(), 3);

        // Sorted chronologically by start_s
        assert!((cues[0].start_s - 5.0).abs() < 1e-6);
        assert!((cues[0].end_s - 7.5).abs() < 1e-6);
        assert_eq!(cues[0].text, "First cue");

        assert!((cues[1].start_s - 8.1).abs() < 1e-6);
        assert!((cues[1].end_s - 9.9).abs() < 1e-6);
        assert_eq!(cues[1].text, "Ratio 1 < 2 kept");

        assert!((cues[2].start_s - 62.5).abs() < 1e-6);
        assert!((cues[2].end_s - 65.25).abs() < 1e-6);
        assert_eq!(cues[2].text, "Second cue\nLine two");
    }

    #[test]
    fn parse_srt_handles_empty_and_garbage_input_without_panicking() {
        assert!(parse_srt("").is_empty());
        assert!(parse_srt("\u{feff}\r\n\r\n").is_empty());
        assert!(parse_srt("not an srt file\n00:xx:00,000 --> nope\ntext").is_empty());
    }
}
