//! Deepcore.
//! Usage: `deepcore [--gpu] [--deck N] [--seed N] [--record FILE | --replay FILE [--speed X]]`.

use termarc::prelude::*;

fn main() -> termarc::Result<()> {
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_secs());
    let mut seed_given = false;
    let (mut record, mut replay, mut speed) = (None::<String>, None::<String>, 1.0f32);
    let mut gpu = false;
    let mut deck = 1usize;
    let mut args = std::env::args().skip(1);
    let need = |v: Option<String>, what: &str| {
        v.ok_or_else(|| termarc::Error::config(format!("{what} needs a value")))
    };
    let number = |v: String, what: &str| {
        v.parse::<u64>()
            .map_err(|_| termarc::Error::config(format!("{what} needs a number")))
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seed" => {
                seed = number(need(args.next(), "--seed")?, "--seed")?;
                seed_given = true;
            }
            "--deck" => deck = number(need(args.next(), "--deck")?, "--deck")?.max(1) as usize,
            "--record" => record = Some(need(args.next(), "--record")?),
            "--replay" => replay = Some(need(args.next(), "--replay")?),
            "--speed" => {
                speed = need(args.next(), "--speed")?
                    .parse()
                    .map_err(|_| termarc::Error::config("--speed needs a number"))?;
            }
            "--gpu" => gpu = true,
            "-h" | "--help" => {
                println!(
                    "deepcore [--gpu] [--deck N] [--seed N] [--record FILE | --replay FILE [--speed X]]"
                );
                return Ok(());
            }
            other => return Err(termarc::Error::config(format!("unknown argument {other}"))),
        }
    }
    let mut base = if gpu {
        App::new().with_backend(GpuBackend::with_options(GpuOptions {
            title: "Deepcore".into(),
            ..GpuOptions::default()
        })?)
    } else {
        App::new().with_backend(TerminalBackend::new()?)
    };
    if let Some(path) = &replay {
        let rec = Recording::load(path)?;
        if !seed_given {
            seed = rec
                .meta("seed")
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| termarc::Error::config("the replay has no seed; pass --seed"))?;
        }
        if let Some(d) = rec.meta("deck").and_then(|s| s.parse().ok()) {
            deck = d;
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
    let mut app = deepcore::configure(base, seed);
    if deck != 1 {
        app.add_system(Stage::Startup, move |w: &mut World| {
            deepcore::load_deck(w, deck)
        });
    }
    app.set_recording_meta("game", "deepcore");
    app.set_recording_meta("seed", seed.to_string());
    app.set_recording_meta("deck", deck.to_string());
    app.run()
}
