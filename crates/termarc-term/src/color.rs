//! Color-depth detection and downsampling (truecolor → 256 → 16 → mono).

use crossterm::style::Color as CtColor;
use termarc_core::{Color, Named};
use termarc_render::ColorDepth;

/// Detect color support from the environment (`NO_COLOR`, `COLORTERM`, `TERM`).
pub fn detect_color_depth() -> ColorDepth {
    detect_color_depth_from(
        std::env::var("NO_COLOR").ok().as_deref(),
        std::env::var("COLORTERM").ok().as_deref(),
        std::env::var("TERM").ok().as_deref(),
    )
}

/// Pure version of [`detect_color_depth`] for testing.
pub fn detect_color_depth_from(
    no_color: Option<&str>,
    colorterm: Option<&str>,
    term: Option<&str>,
) -> ColorDepth {
    if no_color.is_some_and(|v| !v.is_empty()) {
        return ColorDepth::Mono;
    }
    let ct = colorterm.unwrap_or("").to_ascii_lowercase();
    if ct == "truecolor" || ct == "24bit" {
        return ColorDepth::TrueColor;
    }
    let term = term.unwrap_or("").to_ascii_lowercase();
    if term == "dumb" {
        ColorDepth::Mono
    } else if term.contains("256color") || term.contains("direct") {
        ColorDepth::Ansi256
    } else {
        ColorDepth::Ansi16
    }
}

const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];

fn dist2(a: (u8, u8, u8), b: (u8, u8, u8)) -> u32 {
    let d = |x: u8, y: u8| (i32::from(x) - i32::from(y)).pow(2) as u32;
    d(a.0, b.0) + d(a.1, b.1) + d(a.2, b.2)
}

fn nearest_cube_level(v: u8) -> usize {
    CUBE.iter()
        .enumerate()
        .min_by_key(|(_, c)| (i32::from(**c) - i32::from(v)).abs())
        .map(|(i, _)| i)
        .expect("non-empty")
}

/// Nearest xterm-256 palette index (6×6×6 cube 16..=231 or grey ramp 232..=255).
pub fn rgb_to_256(r: u8, g: u8, b: u8) -> u8 {
    let (ri, gi, bi) = (
        nearest_cube_level(r),
        nearest_cube_level(g),
        nearest_cube_level(b),
    );
    let cube_rgb = (CUBE[ri], CUBE[gi], CUBE[bi]);
    let cube_idx = 16 + 36 * ri + 6 * gi + bi;
    let avg = (u32::from(r) + u32::from(g) + u32::from(b)) / 3;
    let grey_i = (avg.saturating_sub(8) / 10).min(23) as u8;
    let grey_v = 8 + 10 * grey_i;
    let grey_idx = 232 + grey_i;
    if dist2((r, g, b), (grey_v, grey_v, grey_v)) < dist2((r, g, b), cube_rgb) {
        grey_idx
    } else {
        cube_idx as u8
    }
}

/// Nearest of the 16 ANSI colors.
pub fn rgb_to_16(r: u8, g: u8, b: u8) -> Named {
    Named::ALL
        .into_iter()
        .min_by_key(|n| dist2((r, g, b), n.rgb()))
        .expect("non-empty")
}

fn named_to_ct(n: Named) -> CtColor {
    match n {
        Named::Black => CtColor::Black,
        Named::Red => CtColor::DarkRed,
        Named::Green => CtColor::DarkGreen,
        Named::Yellow => CtColor::DarkYellow,
        Named::Blue => CtColor::DarkBlue,
        Named::Magenta => CtColor::DarkMagenta,
        Named::Cyan => CtColor::DarkCyan,
        Named::White => CtColor::Grey,
        Named::BrightBlack => CtColor::DarkGrey,
        Named::BrightRed => CtColor::Red,
        Named::BrightGreen => CtColor::Green,
        Named::BrightYellow => CtColor::Yellow,
        Named::BrightBlue => CtColor::Blue,
        Named::BrightMagenta => CtColor::Magenta,
        Named::BrightCyan => CtColor::Cyan,
        Named::BrightWhite => CtColor::White,
    }
}

/// Map an engine color to what this terminal can display.
pub fn to_terminal_color(c: Color, depth: ColorDepth) -> CtColor {
    match (c, depth) {
        (Color::Reset, _) | (_, ColorDepth::Mono) => CtColor::Reset,
        (Color::Named(n), _) => named_to_ct(n),
        (Color::Rgb(r, g, b), ColorDepth::TrueColor) => CtColor::Rgb { r, g, b },
        (Color::Rgb(r, g, b), ColorDepth::Ansi256) => CtColor::AnsiValue(rgb_to_256(r, g, b)),
        (Color::Rgb(r, g, b), ColorDepth::Ansi16) => named_to_ct(rgb_to_16(r, g, b)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection() {
        use ColorDepth::*;
        assert_eq!(
            detect_color_depth_from(Some("1"), Some("truecolor"), None),
            Mono
        );
        assert_eq!(
            detect_color_depth_from(Some(""), Some("truecolor"), None),
            TrueColor
        );
        assert_eq!(
            detect_color_depth_from(None, Some("24bit"), Some("xterm")),
            TrueColor
        );
        assert_eq!(
            detect_color_depth_from(None, None, Some("xterm-256color")),
            Ansi256
        );
        assert_eq!(detect_color_depth_from(None, None, Some("xterm")), Ansi16);
        assert_eq!(detect_color_depth_from(None, None, Some("dumb")), Mono);
        assert_eq!(detect_color_depth_from(None, None, None), Ansi16);
    }

    #[test]
    fn known_256_mappings() {
        assert_eq!(rgb_to_256(0, 0, 0), 16);
        assert_eq!(rgb_to_256(255, 255, 255), 231);
        assert_eq!(rgb_to_256(255, 0, 0), 196);
        assert_eq!(rgb_to_256(0, 255, 0), 46);
        assert_eq!(rgb_to_256(0, 0, 255), 21);
        assert_eq!(rgb_to_256(95, 135, 175), 16 + 36 + 2 * 6 + 3);
        assert_eq!(rgb_to_256(128, 128, 128), 244); // grey ramp: 8 + 10*12 = 128
        assert_eq!(rgb_to_256(18, 18, 18), 233);
    }

    #[test]
    fn known_16_mappings() {
        assert_eq!(rgb_to_16(0, 0, 0), Named::Black);
        assert_eq!(rgb_to_16(250, 5, 5), Named::BrightRed);
        assert_eq!(rgb_to_16(200, 10, 10), Named::Red);
        assert_eq!(rgb_to_16(250, 250, 250), Named::BrightWhite);
        assert_eq!(rgb_to_16(0, 200, 210), Named::Cyan);
    }

    #[test]
    fn every_named_maps_to_itself_at_16() {
        for n in Named::ALL {
            let (r, g, b) = n.rgb();
            assert_eq!(rgb_to_16(r, g, b), n);
        }
    }

    #[test]
    fn to_terminal_by_depth() {
        let c = Color::Rgb(255, 0, 0);
        assert_eq!(
            to_terminal_color(c, ColorDepth::TrueColor),
            CtColor::Rgb { r: 255, g: 0, b: 0 }
        );
        assert_eq!(
            to_terminal_color(c, ColorDepth::Ansi256),
            CtColor::AnsiValue(196)
        );
        assert_eq!(to_terminal_color(c, ColorDepth::Ansi16), CtColor::Red);
        assert_eq!(to_terminal_color(c, ColorDepth::Mono), CtColor::Reset);
        assert_eq!(
            to_terminal_color(Color::Named(Named::Blue), ColorDepth::Ansi256),
            CtColor::DarkBlue
        );
        assert_eq!(
            to_terminal_color(Color::Reset, ColorDepth::TrueColor),
            CtColor::Reset
        );
    }
}
