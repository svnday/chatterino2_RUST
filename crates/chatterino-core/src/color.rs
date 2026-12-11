//! Username colors.

use crate::Rgb;

/// Twitch's default name colors, used for users who never picked one.
const DEFAULT_COLORS: [Rgb; 15] = [
    [0xFF, 0x00, 0x00], // Red
    [0x00, 0x00, 0xFF], // Blue
    [0x00, 0x80, 0x00], // Green
    [0xB2, 0x22, 0x22], // FireBrick
    [0xFF, 0x7F, 0x50], // Coral
    [0x9A, 0xCD, 0x32], // YellowGreen
    [0xFF, 0x45, 0x00], // OrangeRed
    [0x2E, 0x8B, 0x57], // SeaGreen
    [0xDA, 0xA5, 0x20], // GoldenRod
    [0xD2, 0x69, 0x1E], // Chocolate
    [0x5F, 0x9E, 0xA0], // CadetBlue
    [0x1E, 0x90, 0xFF], // DodgerBlue
    [0xFF, 0x69, 0xB4], // HotPink
    [0x8A, 0x2B, 0xE2], // BlueViolet
    [0x00, 0xFF, 0x7F], // SpringGreen
];

/// A stable default color for a login without a chosen color.
pub fn default_for(login: &str) -> Rgb {
    // FNV-1a, so the same user always gets the same color.
    let hash = login.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    DEFAULT_COLORS[hash as usize % DEFAULT_COLORS.len()]
}

/// Lightens dark colors so names stay readable on a dark background, the
/// way Chatterino adjusts colors for its dark theme.
pub fn readable_on_dark(rgb: Rgb) -> Rgb {
    const MIN_LIGHTNESS: f32 = 0.5;
    let (h, s, l) = to_hsl(rgb);
    if l >= MIN_LIGHTNESS {
        return rgb;
    }
    // Very saturated dark blues are especially hard to read; push them further.
    let target = if (200.0..=280.0).contains(&h) && s > 0.5 {
        0.65
    } else {
        MIN_LIGHTNESS
    };
    from_hsl(h, s, target)
}

fn to_hsl([r, g, b]: Rgb) -> (f32, f32, f32) {
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> Rgb {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h as u32 {
        0..60 => (c, x, 0.0),
        60..120 => (x, c, 0.0),
        120..180 => (0.0, c, x),
        180..240 => (0.0, x, c),
        240..300 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to_byte = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [to_byte(r), to_byte(g), to_byte(b)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_color_is_stable() {
        assert_eq!(default_for("pajlada"), default_for("pajlada"));
    }

    #[test]
    fn bright_colors_are_kept() {
        assert_eq!(readable_on_dark([0xFF, 0x69, 0xB4]), [0xFF, 0x69, 0xB4]);
    }

    #[test]
    fn dark_colors_are_lightened() {
        let (_, _, l) = to_hsl(readable_on_dark([0x00, 0x00, 0x80]));
        assert!(l >= 0.6, "{l}");
        let (_, _, l) = to_hsl(readable_on_dark([0x00, 0x00, 0x00]));
        assert!(l >= 0.49, "{l}");
    }

    #[test]
    fn hsl_round_trips() {
        for rgb in [[255, 0, 0], [30, 144, 255], [46, 139, 87], [128, 128, 128]] {
            let (h, s, l) = to_hsl(rgb);
            let back = from_hsl(h, s, l);
            for i in 0..3 {
                assert!(
                    (i32::from(back[i]) - i32::from(rgb[i])).abs() <= 1,
                    "{rgb:?} -> {back:?}"
                );
            }
        }
    }
}
