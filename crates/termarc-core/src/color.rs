/// The 16 standard ANSI colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum Named {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
}

impl Named {
    /// All 16 colors in ANSI index order.
    pub const ALL: [Named; 16] = [
        Named::Black,
        Named::Red,
        Named::Green,
        Named::Yellow,
        Named::Blue,
        Named::Magenta,
        Named::Cyan,
        Named::White,
        Named::BrightBlack,
        Named::BrightRed,
        Named::BrightGreen,
        Named::BrightYellow,
        Named::BrightBlue,
        Named::BrightMagenta,
        Named::BrightCyan,
        Named::BrightWhite,
    ];

    /// ANSI index 0..16.
    pub fn index(self) -> u8 {
        self as u8
    }

    /// Typical RGB value (xterm defaults), used for downsampling and pixel backends.
    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            Named::Black => (0, 0, 0),
            Named::Red => (205, 0, 0),
            Named::Green => (0, 205, 0),
            Named::Yellow => (205, 205, 0),
            Named::Blue => (0, 0, 238),
            Named::Magenta => (205, 0, 205),
            Named::Cyan => (0, 205, 205),
            Named::White => (229, 229, 229),
            Named::BrightBlack => (127, 127, 127),
            Named::BrightRed => (255, 0, 0),
            Named::BrightGreen => (0, 255, 0),
            Named::BrightYellow => (255, 255, 0),
            Named::BrightBlue => (92, 92, 255),
            Named::BrightMagenta => (255, 0, 255),
            Named::BrightCyan => (0, 255, 255),
            Named::BrightWhite => (255, 255, 255),
        }
    }
}

/// A backend-agnostic color. Backends downsample to whatever they support.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Color {
    /// The backend's default foreground/background.
    #[default]
    Reset,
    /// One of the 16 ANSI colors.
    Named(Named),
    /// 24-bit color.
    Rgb(u8, u8, u8),
}

impl Color {
    /// Black.
    pub const BLACK: Color = Color::Rgb(0, 0, 0);
    /// White.
    pub const WHITE: Color = Color::Rgb(255, 255, 255);
    /// Mid grey.
    pub const GREY: Color = Color::Rgb(128, 128, 128);
    /// Dark grey.
    pub const DARK_GREY: Color = Color::Rgb(64, 64, 64);
    /// Red.
    pub const RED: Color = Color::Rgb(220, 50, 47);
    /// Green.
    pub const GREEN: Color = Color::Rgb(80, 200, 80);
    /// Blue.
    pub const BLUE: Color = Color::Rgb(70, 110, 230);
    /// Yellow.
    pub const YELLOW: Color = Color::Rgb(240, 210, 60);
    /// Orange.
    pub const ORANGE: Color = Color::Rgb(240, 140, 40);
    /// Cyan.
    pub const CYAN: Color = Color::Rgb(60, 200, 210);
    /// Magenta.
    pub const MAGENTA: Color = Color::Rgb(200, 90, 210);

    /// Create an RGB color.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color::Rgb(r, g, b)
    }

    /// RGB approximation (`Reset` maps to `None`).
    pub fn to_rgb(self) -> Option<(u8, u8, u8)> {
        match self {
            Color::Reset => None,
            Color::Named(n) => Some(n.rgb()),
            Color::Rgb(r, g, b) => Some((r, g, b)),
        }
    }

    /// Scale brightness by `factor` (0.0 = black, 1.0 = unchanged). `Reset` is unchanged.
    pub fn scale(self, factor: f32) -> Color {
        match self.to_rgb() {
            None => self,
            Some((r, g, b)) => {
                let f = factor.max(0.0);
                let s = |c: u8| (f32::from(c) * f).round().clamp(0.0, 255.0) as u8;
                Color::Rgb(s(r), s(g), s(b))
            }
        }
    }

    /// Linear blend toward `other` by `t` in 0..=1. Falls back to `self` if either is `Reset`.
    pub fn lerp(self, other: Color, t: f32) -> Color {
        match (self.to_rgb(), other.to_rgb()) {
            (Some(a), Some(b)) => {
                let t = t.clamp(0.0, 1.0);
                let m =
                    |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
                Color::Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
            }
            _ => self,
        }
    }

    /// Greyscale version (luma-weighted).
    pub fn desaturate(self) -> Color {
        match self.to_rgb() {
            None => self,
            Some((r, g, b)) => {
                let l = (0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)).round()
                    as u8;
                Color::Rgb(l, l, l)
            }
        }
    }
}

impl From<Named> for Color {
    fn from(n: Named) -> Self {
        Color::Named(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_and_lerp() {
        assert_eq!(Color::Rgb(100, 200, 50).scale(0.5), Color::Rgb(50, 100, 25));
        assert_eq!(
            Color::Rgb(200, 200, 200).scale(2.0),
            Color::Rgb(255, 255, 255)
        );
        assert_eq!(Color::Reset.scale(0.5), Color::Reset);
        assert_eq!(
            Color::BLACK.lerp(Color::WHITE, 0.5),
            Color::Rgb(128, 128, 128)
        );
        assert_eq!(Color::BLACK.lerp(Color::WHITE, 7.0), Color::WHITE);
        assert_eq!(Color::Reset.lerp(Color::WHITE, 0.5), Color::Reset);
    }

    #[test]
    fn named_indices() {
        for (i, n) in Named::ALL.iter().enumerate() {
            assert_eq!(n.index() as usize, i);
        }
        assert_eq!(Color::from(Named::Red).to_rgb(), Some((205, 0, 0)));
    }

    #[test]
    fn desaturate_is_grey() {
        let Color::Rgb(r, g, b) = Color::ORANGE.desaturate() else {
            panic!()
        };
        assert!(r == g && g == b);
    }
}
