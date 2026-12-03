use termarc_core::{Attrs, Color, Glyph};

/// Colors and attributes for text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Style {
    /// Foreground color.
    pub fg: Color,
    /// Background color (`None` = transparent).
    pub bg: Option<Color>,
    /// Attributes.
    pub attrs: Attrs,
}

impl Style {
    /// Default colors, transparent background.
    pub const DEFAULT: Style = Style {
        fg: Color::Reset,
        bg: None,
        attrs: Attrs::NONE,
    };

    /// Style with a foreground color.
    pub const fn fg(c: Color) -> Self {
        Style {
            fg: c,
            bg: None,
            attrs: Attrs::NONE,
        }
    }
    /// Set the background.
    pub const fn on(mut self, bg: Color) -> Self {
        self.bg = Some(bg);
        self
    }
    /// Add attributes.
    pub fn with(mut self, a: Attrs) -> Self {
        self.attrs |= a;
        self
    }
    /// A glyph of `ch` in this style.
    pub const fn glyph(self, ch: char) -> Glyph {
        Glyph {
            ch,
            fg: self.fg,
            bg: self.bg,
            attrs: self.attrs,
        }
    }
}

/// Box border character sets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BorderStyle {
    /// `┌─┐│└┘`
    #[default]
    Single,
    /// `╔═╗║╚╝`
    Double,
    /// `╭─╮│╰╯`
    Rounded,
    /// `┏━┓┃┗┛`
    Thick,
    /// `+-+|++`
    Ascii,
}

impl BorderStyle {
    /// `[top-left, top-right, bottom-left, bottom-right, horizontal, vertical]`.
    pub fn chars(self) -> [char; 6] {
        match self {
            BorderStyle::Single => ['┌', '┐', '└', '┘', '─', '│'],
            BorderStyle::Double => ['╔', '╗', '╚', '╝', '═', '║'],
            BorderStyle::Rounded => ['╭', '╮', '╰', '╯', '─', '│'],
            BorderStyle::Thick => ['┏', '┓', '┗', '┛', '━', '┃'],
            BorderStyle::Ascii => ['+', '+', '+', '+', '-', '|'],
        }
    }
}

/// A run of text in one style.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    /// The text.
    pub text: String,
    /// Its style.
    pub style: Style,
}

impl Span {
    /// Text in the given style.
    pub fn styled(text: impl Into<String>, style: Style) -> Self {
        Span {
            text: text.into(),
            style,
        }
    }
    /// Text in the default style.
    pub fn raw(text: impl Into<String>) -> Self {
        Span::styled(text, Style::DEFAULT)
    }
}

impl From<&str> for Span {
    fn from(s: &str) -> Self {
        Span::raw(s)
    }
}
impl From<String> for Span {
    fn from(s: String) -> Self {
        Span::raw(s)
    }
}

/// A line of styled spans.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Line(pub Vec<Span>);

impl Line {
    /// A line of one span.
    pub fn styled(text: impl Into<String>, style: Style) -> Self {
        Line(vec![Span::styled(text, style)])
    }
    /// Append a span (builder style).
    pub fn push(mut self, span: impl Into<Span>) -> Self {
        self.0.push(span.into());
        self
    }
    /// Concatenated text without styles.
    pub fn plain(&self) -> String {
        self.0.iter().map(|s| s.text.as_str()).collect()
    }
}

impl From<&str> for Line {
    fn from(s: &str) -> Self {
        Line(vec![Span::raw(s)])
    }
}
impl From<String> for Line {
    fn from(s: String) -> Self {
        Line(vec![Span::raw(s)])
    }
}
impl From<Span> for Line {
    fn from(s: Span) -> Self {
        Line(vec![s])
    }
}
