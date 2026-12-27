//! Session-state banner for the viewer: a retained frame must never look live.

const GLYPH_WIDTH: usize = 5;
const GLYPH_HEIGHT: usize = 7;
const GLYPH_ADVANCE: usize = GLYPH_WIDTH + 1;
/// Opaque, so drawing the same banner twice leaves the pixels unchanged.
const BAND: u32 = 0x001B_2229;
const CONNECTING_INK: u32 = 0x00FF_C24B;
const CLOSED_INK: u32 = 0x00F2_6B6B;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Connecting,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub severity: Severity,
}

/// `None` while connected, so the healthy path stays allocation-free.
pub fn notice(phase: &str, reason: Option<&str>, attempts: u64) -> Option<Notice> {
    let (headline, severity) = match phase {
        "reconnecting" => (
            format!(
                "Connection lost — reconnecting (attempt {})",
                attempts.max(1)
            ),
            Severity::Connecting,
        ),
        "stopped" => ("Disconnected".to_string(), Severity::Closed),
        _ => return None,
    };
    let mut text = headline;
    if let Some(reason) = reason.and_then(|reason| reason.lines().next()) {
        let reason = reason.trim();
        if !reason.is_empty() {
            text.push('\n');
            text.push_str(reason);
        }
    }
    Some(Notice {
        text: text.to_uppercase(),
        severity,
    })
}

pub fn draw(notice: &Notice, buf: &mut [u32], width: usize) {
    if width == 0 || buf.len() < width {
        return;
    }
    let height = buf.len() / width;
    let scale = (width / 320).clamp(1, 6);
    let lines: Vec<&str> = notice.text.lines().collect();
    let padding = 2 * scale;
    let text_height =
        lines.len() * GLYPH_HEIGHT * scale + lines.len().saturating_sub(1) * 2 * scale;
    let band = (text_height + 2 * padding).min(height);
    for row in buf[..band * width].chunks_mut(width) {
        row.fill(BAND);
    }
    let ink = match notice.severity {
        Severity::Connecting => CONNECTING_INK,
        Severity::Closed => CLOSED_INK,
    };
    let columns = (width / (GLYPH_ADVANCE * scale)).max(1);
    for (index, line) in lines.iter().enumerate() {
        let top = padding + index * (GLYPH_HEIGHT + 2) * scale;
        if top >= band {
            break;
        }
        let glyphs = line.chars().take(columns).collect::<Vec<_>>();
        let left = width.saturating_sub(glyphs.len() * GLYPH_ADVANCE * scale) / 2;
        for (column, character) in glyphs.iter().enumerate() {
            // Reason strings are arbitrary error text; show the placeholder
            // for characters the font has no glyph for instead of a gap.
            let Some(rows) = glyph(*character).or(glyph('?')) else {
                continue;
            };
            let origin = left + column * GLYPH_ADVANCE * scale;
            for row in 0..GLYPH_HEIGHT {
                let bits = (rows >> (8 * (GLYPH_HEIGHT - 1 - row))) & 0x1F;
                for bit in 0..GLYPH_WIDTH {
                    if bits & (1 << (GLYPH_WIDTH - 1 - bit)) == 0 {
                        continue;
                    }
                    let x = origin + bit * scale;
                    if x >= width {
                        continue;
                    }
                    let x_end = (x + scale).min(width);
                    for y in top + row * scale..(top + row * scale + scale).min(band) {
                        let line_start = y * width;
                        buf[line_start + x..line_start + x_end].fill(ink);
                    }
                }
            }
        }
    }
}

fn glyph(character: char) -> Option<u64> {
    let character = match character {
        '—' | '–' => '-',
        other => other,
    };
    GLYPHS
        .iter()
        .find(|(key, _)| *key == character)
        .map(|(_, rows)| *rows)
}

/// Rows top to bottom, one byte each, five significant bits with the left column
/// in the high bit: readable as a stacked shape, and short enough to stay on one
/// line under rustfmt's array width.
const GLYPHS: &[(char, u64)] = &[
    ('A', 0x0E_11_11_1F_11_11_11),
    ('B', 0x1E_11_11_1E_11_11_1E),
    ('C', 0x0E_11_10_10_10_11_0E),
    ('D', 0x1E_11_11_11_11_11_1E),
    ('E', 0x1F_10_10_1E_10_10_1F),
    ('F', 0x1F_10_10_1E_10_10_10),
    ('G', 0x0E_11_10_17_11_11_0F),
    ('H', 0x11_11_11_1F_11_11_11),
    ('I', 0x0E_04_04_04_04_04_0E),
    ('J', 0x07_02_02_02_02_12_0C),
    ('K', 0x11_12_14_18_14_12_11),
    ('L', 0x10_10_10_10_10_10_1F),
    ('M', 0x11_1B_15_15_11_11_11),
    ('N', 0x11_19_15_13_11_11_11),
    ('O', 0x0E_11_11_11_11_11_0E),
    ('P', 0x1E_11_11_1E_10_10_10),
    ('Q', 0x0E_11_11_11_15_12_0D),
    ('R', 0x1E_11_11_1E_14_12_11),
    ('S', 0x0F_10_10_0E_01_01_1E),
    ('T', 0x1F_04_04_04_04_04_04),
    ('U', 0x11_11_11_11_11_11_0E),
    ('V', 0x11_11_11_11_11_0A_04),
    ('W', 0x11_11_11_15_15_1B_11),
    ('X', 0x11_11_0A_04_0A_11_11),
    ('Y', 0x11_11_0A_04_04_04_04),
    ('Z', 0x1F_01_02_04_08_10_1F),
    ('0', 0x0E_11_13_15_19_11_0E),
    ('1', 0x04_0C_04_04_04_04_0E),
    ('2', 0x0E_11_01_02_04_08_1F),
    ('3', 0x1F_02_04_02_01_11_0E),
    ('4', 0x02_06_0A_12_1F_02_02),
    ('5', 0x1F_10_1E_01_01_11_0E),
    ('6', 0x06_08_10_1E_11_11_0E),
    ('7', 0x1F_01_02_04_08_08_08),
    ('8', 0x0E_11_11_0E_11_11_0E),
    ('9', 0x0E_11_11_0F_01_02_0C),
    (' ', 0x00_00_00_00_00_00_00),
    ('-', 0x00_00_00_1F_00_00_00),
    ('.', 0x00_00_00_00_00_0C_0C),
    (',', 0x00_00_00_00_0C_04_08),
    (':', 0x00_0C_0C_00_0C_0C_00),
    ('/', 0x01_01_02_04_08_10_10),
    ('(', 0x02_04_08_08_08_04_02),
    (')', 0x08_04_02_02_02_04_08),
    ('!', 0x04_04_04_04_04_00_04),
    ('?', 0x0E_11_01_02_04_00_04),
    ('_', 0x00_00_00_00_00_00_1F),
    ('\'', 0x04_04_00_00_00_00_00),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connected_draws_nothing() {
        assert_eq!(notice("connected", Some("ignored"), 4), None);
    }

    #[test]
    fn reconnecting_names_the_attempt_and_the_last_reason() {
        let notice = notice("reconnecting", Some("heartbeat timeout"), 3).unwrap();
        assert_eq!(notice.severity, Severity::Connecting);
        assert_eq!(
            notice.text,
            "CONNECTION LOST — RECONNECTING (ATTEMPT 3)\nHEARTBEAT TIMEOUT"
        );
    }

    #[test]
    fn the_first_outage_attempt_is_one_not_zero() {
        assert_eq!(
            notice("reconnecting", None, 0).unwrap().text,
            "CONNECTION LOST — RECONNECTING (ATTEMPT 1)"
        );
        assert_eq!(
            notice("reconnecting", Some("   "), 1).unwrap().text,
            "CONNECTION LOST — RECONNECTING (ATTEMPT 1)"
        );
    }

    #[test]
    fn stopped_reports_closure_instead_of_an_attempt() {
        let notice = notice("stopped", Some("remote stream ended"), 9).unwrap();
        assert_eq!(notice.severity, Severity::Closed);
        assert_eq!(notice.text, "DISCONNECTED\nREMOTE STREAM ENDED");
    }

    #[test]
    fn every_reachable_character_has_a_glyph() {
        for text in [
            notice("reconnecting", Some("heartbeat timeout"), 11)
                .unwrap()
                .text,
            notice("stopped", Some("socket write deadline"), 2)
                .unwrap()
                .text,
            "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 -.,:/()!?_".to_string(),
        ] {
            for character in text.chars().filter(|character| *character != '\n') {
                assert!(glyph(character).is_some(), "no glyph for {character:?}");
            }
        }
    }

    #[test]
    fn the_band_covers_the_top_and_leaves_the_frame_below() {
        let (width, height) = (320, 40);
        let mut buf = vec![0x00FF_FFFFu32; width * height];
        let notice = notice("reconnecting", Some("video stalled"), 2).unwrap();
        draw(&notice, &mut buf, width);
        assert!(buf[..width].iter().all(|pixel| *pixel == BAND));
        assert!(buf.contains(&CONNECTING_INK));
        assert!(buf[height / 2 * width..]
            .iter()
            .all(|pixel| *pixel == 0x00FF_FFFF));
        let once = buf.clone();
        draw(&notice, &mut buf, width);
        assert_eq!(buf, once);
    }

    #[test]
    fn a_surface_too_small_for_the_text_still_draws() {
        // Widths below one glyph advance used to underflow the centering.
        for width in [1, 4, 5, 8] {
            let mut buf = vec![0u32; width * 8];
            let notice = notice("stopped", Some("a reason that cannot fit"), 1).unwrap();
            draw(&notice, &mut buf, width);
            assert_eq!(buf.len(), width * 8);
            assert!(buf.contains(&CLOSED_INK));
        }
    }

    #[test]
    fn characters_without_a_glyph_draw_the_placeholder() {
        let render = |text: &str| {
            let mut buf = vec![0u32; 320 * 40];
            let notice = Notice {
                text: text.to_owned(),
                severity: Severity::Closed,
            };
            draw(&notice, &mut buf, 320);
            buf
        };
        assert_eq!(render("%"), render("?"));
        assert!(render("%").contains(&CLOSED_INK));
    }

    #[test]
    fn scaled_text_paints_every_glyph_pixel() {
        // 640 is the width the reconnect harness runs at, and the scale factor
        // is what the row clamp used to get wrong.
        let (width, height) = (640, 120);
        let scale = width / 320;
        let mut buf = vec![0u32; width * height];
        let notice = notice("reconnecting", Some("video stalled"), 2).unwrap();
        draw(&notice, &mut buf, width);
        let bits: u32 = notice
            .text
            .lines()
            .flat_map(|line| line.chars())
            .filter_map(glyph)
            .map(|rows| {
                (0..GLYPH_HEIGHT)
                    .map(|row| ((rows >> (8 * (GLYPH_HEIGHT - 1 - row))) & 0x1F).count_ones())
                    .sum::<u32>()
            })
            .sum();
        assert_eq!(
            buf.iter().filter(|pixel| **pixel == CONNECTING_INK).count(),
            bits as usize * scale * scale
        );
        assert!(buf[..width].iter().all(|pixel| *pixel == BAND));
    }
}
