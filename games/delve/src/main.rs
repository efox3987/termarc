//! Delve on the terminal. Usage: `delve [--seed N]`.

use termarc::prelude::*;

fn main() -> termarc::Result<()> {
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_secs());
    let mut debug_panic = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seed" => {
                seed = args
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| termarc::Error::config("--seed needs a number"))?;
            }
            "--debug-panic" => debug_panic = true,
            "-h" | "--help" => {
                println!("delve [--seed N]   a termarc roguelike");
                return Ok(());
            }
            other => return Err(termarc::Error::config(format!("unknown argument {other}"))),
        }
    }
    let mut app = delve::configure(App::new().with_backend(TerminalBackend::new()?), seed);
    if debug_panic {
        // Crash mid-game (raw mode + alternate screen active) to verify terminal restoration.
        app.add_system(Stage::Update, |w: &mut World| {
            if w.resource::<Time>().frame >= 2 {
                panic!("debug panic: the terminal should be restored");
            }
        });
    }
    app.run()
}
