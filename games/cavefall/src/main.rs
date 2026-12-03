//! Cavefall on the terminal.
//! Usage: `cavefall [--seed N] [--record FILE | --replay FILE [--speed X]]`.

use termarc::prelude::*;

fn main() -> termarc::Result<()> {
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_secs());
    let mut seed_given = false;
    let (mut record, mut replay, mut speed) = (None::<String>, None::<String>, 1.0f32);
    let mut args = std::env::args().skip(1);
    let need = |v: Option<String>, what: &str| {
        v.ok_or_else(|| termarc::Error::config(format!("{what} needs a value")))
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seed" => {
                seed = need(args.next(), "--seed")?
                    .parse()
                    .map_err(|_| termarc::Error::config("--seed needs a number"))?;
                seed_given = true;
            }
            "--record" => record = Some(need(args.next(), "--record")?),
            "--replay" => replay = Some(need(args.next(), "--replay")?),
            "--speed" => {
                speed = need(args.next(), "--speed")?
                    .parse()
                    .map_err(|_| termarc::Error::config("--speed needs a number"))?;
            }
            "-h" | "--help" => {
                println!("cavefall [--seed N] [--record FILE | --replay FILE [--speed X]]");
                return Ok(());
            }
            other => return Err(termarc::Error::config(format!("unknown argument {other}"))),
        }
    }
    let mut base = App::new().with_backend(TerminalBackend::new()?);
    if let Some(path) = &replay {
        let rec = Recording::load(path)?;
        if !seed_given {
            seed = rec
                .meta("seed")
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| termarc::Error::config("the replay has no seed; pass --seed"))?;
        }
        base = base.replay(
            rec,
            ReplayOptions {
                speed,
                ..Default::default()
            },
        );
    } else if let Some(path) = &record {
        base = base.record_to(path);
    }
    let mut app = cavefall::configure(base, seed);
    app.set_recording_meta("game", "cavefall");
    app.set_recording_meta("seed", seed.to_string());
    app.run()
}
