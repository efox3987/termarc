//! Plugins: reusable bundles of app configuration.

use crate::{App, AppExit, Input, Stage};
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use termarc_ecs::World;
use termarc_input::KeyEvent;

/// A reusable piece of app configuration (resources, systems, other plugins).
pub trait Plugin: 'static {
    /// Configure the app.
    fn build(&self, app: &mut App);
}

/// The usual plugins for a game: [`LogPlugin`] (if `TERMARC_LOG` is set) and [`ExitOnCtrlC`].
pub struct DefaultPlugins;

impl Plugin for DefaultPlugins {
    fn build(&self, app: &mut App) {
        if let Some(lp) = LogPlugin::from_env() {
            app.add_plugin(lp);
        }
        app.add_plugin(ExitOnCtrlC);
    }
}

/// Sends [`AppExit`] when ctrl+c is pressed (raw-mode terminals don't raise SIGINT).
pub struct ExitOnCtrlC;

impl Plugin for ExitOnCtrlC {
    fn build(&self, app: &mut App) {
        app.add_system(Stage::PreUpdate, |w: &mut World| {
            if w.resource::<Input>().just_pressed(KeyEvent::ctrl('c')) {
                w.send_event(AppExit);
            }
        });
    }
}

/// Routes the `log` crate to a file (the terminal is busy drawing the game).
pub struct LogPlugin {
    /// Log file path.
    pub path: PathBuf,
    /// Maximum level.
    pub level: log::LevelFilter,
}

impl LogPlugin {
    /// From `TERMARC_LOG=path[:level]`, e.g. `TERMARC_LOG=game.log:debug`.
    pub fn from_env() -> Option<Self> {
        Self::parse(&std::env::var("TERMARC_LOG").ok()?)
    }

    /// Parse `path[:level]` (level defaults to `info`).
    pub fn parse(spec: &str) -> Option<Self> {
        if spec.is_empty() {
            return None;
        }
        let (path, level) = match spec.rsplit_once(':') {
            Some((p, l)) if !p.is_empty() && l.parse::<log::LevelFilter>().is_ok() => {
                (p.to_string(), l.parse().expect("checked"))
            }
            _ => (spec.to_string(), log::LevelFilter::Info),
        };
        Some(LogPlugin {
            path: path.into(),
            level,
        })
    }
}

struct FileLogger {
    file: Mutex<File>,
    level: log::LevelFilter,
}

impl log::Log for FileLogger {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= self.level
    }
    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            if let Ok(mut f) = self.file.lock() {
                let _ = writeln!(f, "[{:<5} {}] {}", r.level(), r.target(), r.args());
            }
        }
    }
    fn flush(&self) {
        if let Ok(mut f) = self.file.lock() {
            let _ = f.flush();
        }
    }
}

impl Plugin for LogPlugin {
    fn build(&self, _app: &mut App) {
        match File::create(&self.path) {
            Ok(file) => {
                let logger = FileLogger {
                    file: Mutex::new(file),
                    level: self.level,
                };
                if log::set_boxed_logger(Box::new(logger)).is_ok() {
                    log::set_max_level(self.level);
                }
            }
            Err(e) => eprintln!("termarc: cannot open log file {}: {e}", self.path.display()),
        }
    }
}
