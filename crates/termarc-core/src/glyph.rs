use crate::Color;
use std::ops::{BitOr, BitOrAssign};

/// Text attributes (a small bitset).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Attrs(u8);

impl Attrs {
    /// No attributes.
    pub const NONE: Attrs = Attrs(0);
    /// Bold / bright.
    pub const BOLD: Attrs = Attrs(1);
    /// Dim / faint.
    pub const DIM: Attrs = Attrs(1 << 1);
    /// Italic.
    pub const ITALIC: Attrs = Attrs(1 << 2);
    /// Underline.
    pub const UNDERLINE: Attrs = Attrs(1 << 3);
    /// Swap foreground and background.
    pub const REVERSE: Attrs = Attrs(1 << 4);

    /// Whether all bits of `other` are set.
    pub fn contains(self, other: Attrs) -> bool {
        self.0 & other.0 == other.0
    }
    /// Whether no bits are set.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
    /// Raw bits.
    pub fn bits(self) -> u8 {
        self.0
    }
}

impl BitOr for Attrs {
    type Output = Attrs;
    fn bitor(self, o: Attrs) -> Attrs {
        Attrs(self.0 | o.0)
    }
}
impl BitOrAssign for Attrs {
    fn bitor_assign(&mut self, o: Attrs) {
        self.0 |= o.0;
    }
}

/// A single character cell: character, colors and attributes.
///
/// `bg: None` means "transparent": the background of whatever is beneath is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Glyph {
    /// The character to draw.
    pub ch: char,
    /// Foreground color.
    pub fg: Color,
    /// Background color, or `None` to keep the underlying background.
    pub bg: Option<Color>,
    /// Text attributes.
    pub attrs: Attrs,
}

impl Default for Glyph {
    fn default() -> Self {
        Glyph::BLANK
    }
}

impl Glyph {
    /// A space with default colors and an opaque default background.
    pub const BLANK: Glyph = Glyph {
        ch: ' ',
        fg: Color::Reset,
        bg: Some(Color::Reset),
        attrs: Attrs::NONE,
    };

    /// A glyph with default colors and a transparent background.
    pub const fn new(ch: char) -> Self {
        Glyph {
            ch,
            fg: Color::Reset,
            bg: None,
            attrs: Attrs::NONE,
        }
    }
    /// Set the foreground color.
    pub const fn fg(mut self, c: Color) -> Self {
        self.fg = c;
        self
    }
    /// Set an opaque background color.
    pub const fn bg(mut self, c: Color) -> Self {
        self.bg = Some(c);
        self
    }
    /// Add attributes.
    pub const fn attrs(mut self, a: Attrs) -> Self {
        self.attrs = Attrs(self.attrs.0 | a.0);
        self
    }
    /// Shorthand for adding [`Attrs::BOLD`].
    pub const fn bold(self) -> Self {
        self.attrs(Attrs::BOLD)
    }
}

impl From<char> for Glyph {
    fn from(ch: char) -> Self {
        Glyph::new(ch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder() {
        let g = Glyph::new('@').fg(Color::YELLOW).bg(Color::BLACK).bold();
        assert_eq!(g.ch, '@');
        assert_eq!(g.fg, Color::YELLOW);
        assert_eq!(g.bg, Some(Color::BLACK));
        assert!(g.attrs.contains(Attrs::BOLD));
        assert!(!g.attrs.contains(Attrs::ITALIC));
    }

    #[test]
    fn attrs_bitset() {
        let a = Attrs::BOLD | Attrs::UNDERLINE;
        assert!(a.contains(Attrs::BOLD) && a.contains(Attrs::UNDERLINE));
        assert!(!a.contains(Attrs::BOLD | Attrs::DIM));
        assert!(Attrs::NONE.is_empty());
    }
}
