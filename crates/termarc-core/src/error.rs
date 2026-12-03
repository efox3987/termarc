use std::fmt;

/// Errors produced by termarc crates.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// An I/O error from a backend (terminal, file, ...).
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    /// A backend-specific failure.
    #[error("backend error: {0}")]
    Backend(String),
    /// The application was configured incorrectly (e.g. a system ordering cycle).
    #[error("configuration error: {0}")]
    Config(String),
    /// Malformed input data (e.g. a replay file).
    #[error("parse error: {0}")]
    Parse(String),
}

impl Error {
    /// Build a [`Error::Backend`] from anything displayable.
    pub fn backend(msg: impl fmt::Display) -> Self {
        Error::Backend(msg.to_string())
    }
    /// Build a [`Error::Config`] from anything displayable.
    pub fn config(msg: impl fmt::Display) -> Self {
        Error::Config(msg.to_string())
    }
    /// Build a [`Error::Parse`] from anything displayable.
    pub fn parse(msg: impl fmt::Display) -> Self {
        Error::Parse(msg.to_string())
    }
}

/// Convenience alias for `Result<T, termarc_core::Error>`.
pub type Result<T, E = Error> = std::result::Result<T, E>;
