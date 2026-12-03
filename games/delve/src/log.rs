//! The message log.

use termarc::prelude::*;

/// Messages shown at the bottom of the screen (newest last).
#[derive(Clone, Debug, Default)]
pub struct GameLog {
    /// All messages (capped).
    pub lines: Vec<Line>,
}

impl GameLog {
    const CAP: usize = 200;

    /// Add a plain message.
    pub fn add(&mut self, text: impl Into<String>) {
        self.add_line(Line::from(text.into()));
    }
    /// Add a colored message.
    pub fn add_colored(&mut self, text: impl Into<String>, color: Color) {
        self.add_line(Line::styled(text.into(), Style::fg(color)));
    }
    /// Add a styled line.
    pub fn add_line(&mut self, line: Line) {
        self.lines.push(line);
        if self.lines.len() > Self::CAP {
            self.lines.remove(0);
        }
    }
    /// Plain text of the last message.
    pub fn last(&self) -> Option<String> {
        self.lines.last().map(Line::plain)
    }
}

/// Shorthand: append a colored message to the [`GameLog`] resource.
pub fn msg(world: &World, text: impl Into<String>, color: Color) {
    world.resource_mut::<GameLog>().add_colored(text, color);
}
