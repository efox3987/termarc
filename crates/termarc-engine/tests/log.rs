//! LogPlugin installs a process-global logger, so it gets its own test binary.
#![allow(missing_docs)]

use termarc_engine::{App, LogPlugin};

#[test]
fn parse_specs() {
    let p = LogPlugin::parse("game.log:debug").unwrap();
    assert_eq!(
        (p.path.to_str().unwrap(), p.level),
        ("game.log", log::LevelFilter::Debug)
    );
    let p = LogPlugin::parse("C:/x/game.log").unwrap();
    assert_eq!(
        (p.path.to_str().unwrap(), p.level),
        ("C:/x/game.log", log::LevelFilter::Info)
    );
    let p = LogPlugin::parse("weird:name.log").unwrap();
    assert_eq!(p.path.to_str().unwrap(), "weird:name.log");
    assert!(LogPlugin::parse("").is_none());
}

#[test]
fn logs_to_file_respecting_level() {
    let dir = std::env::temp_dir().join(format!("termarc-log-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("game.log");
    let _app = App::headless(1, 1).with_plugin(LogPlugin {
        path: path.clone(),
        level: log::LevelFilter::Info,
    });
    log::info!("hello from the game");
    log::debug!("too verbose");
    log::logger().flush();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("hello from the game"), "{text}");
    assert!(!text.contains("too verbose"));
    std::fs::remove_dir_all(&dir).ok();
}
