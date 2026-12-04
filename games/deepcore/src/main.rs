//! Deepcore.
//! Usage: `deepcore [--gpu] [--deck N | --arena] [--difficulty easy|normal|hard] [--seed N]
//! [--scores FILE] [--mute] [--volume 0-100] [--record FILE | --replay FILE [--speed X]]`.
//!
//! Sound plays on the default device (silently if there is none, or with `--mute` or
//! `TERMARC_AUDIO=off`); `m` toggles the music in game.
//!
//! Without `--deck` or `--arena` it opens on the title screen. High scores live in
//! `$XDG_DATA_HOME/deepcore/scores` (or `~/.local/share/...`) unless `--scores` says
//! otherwise; replays never touch them.

use deepcore::progress::{Difficulty, HighScores, Session};
use termarc::prelude::*;

const USAGE: &str = "deepcore [--gpu] [--deck N | --arena] [--difficulty easy|normal|hard] [--seed N] [--scores FILE] [--mute] [--volume 0-100] [--record FILE | --replay FILE [--speed X]]";

fn difficulty(s: &str) -> termarc::Result<Difficulty> {
    match s {
        "easy" => Ok(Difficulty::Easy),
        "normal" => Ok(Difficulty::Normal),
        "hard" => Ok(Difficulty::Hard),
        _ => Err(termarc::Error::config(
            "--difficulty is easy, normal or hard",
        )),
    }
}

fn main() -> termarc::Result<()> {
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_secs());
    let mut seed_given = false;
    let (mut record, mut replay, mut speed) = (None::<String>, None::<String>, 1.0f32);
    let mut gpu = false;
    let mut deck = None::<usize>;
    let mut arena = false;
    let mut diff = Difficulty::Normal;
    let mut scores = HighScores::default_path();
    let mut mute = false;
    let mut volume = 80u64;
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
            "--deck" => {
                let n = number(need(args.next(), "--deck")?, "--deck")?;
                deck = Some(n.clamp(1, deepcore::level::DECKS.len() as u64) as usize);
            }
            "--arena" => arena = true,
            "--difficulty" => diff = difficulty(&need(args.next(), "--difficulty")?)?,
            "--scores" => scores = Some(need(args.next(), "--scores")?.into()),
            "--mute" => mute = true,
            "--volume" => volume = number(need(args.next(), "--volume")?, "--volume")?.min(100),
            "--record" => record = Some(need(args.next(), "--record")?),
            "--replay" => replay = Some(need(args.next(), "--replay")?),
            "--speed" => {
                speed = need(args.next(), "--speed")?
                    .parse()
                    .map_err(|_| termarc::Error::config("--speed needs a number"))?;
            }
            "--gpu" => gpu = true,
            "-h" | "--help" => {
                println!("{USAGE}");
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
        // a replay starts the way the recording did
        deck = rec.meta("deck").and_then(|s| s.parse().ok());
        arena = rec.meta("arena") == Some("1");
        if let Some(d) = rec.meta("difficulty") {
            diff = difficulty(d)?;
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
    let base = base.with_plugin(termarc::audio::plugin(mute));
    let mut app = if deck.is_some() || arena {
        deepcore::configure_playing(base, seed)
    } else {
        deepcore::configure(base, seed)
    };
    app.world_mut()
        .insert_resource(deepcore::audio::SoundSettings {
            volume: volume as f32 / 100.0,
            music: true,
        });
    app.add_system(Stage::Startup, move |w: &mut World| {
        if arena {
            deepcore::start_arena(w, diff);
        } else if let Some(n) = deck {
            deepcore::start_campaign(w, diff);
            if n != 1 {
                deepcore::load_deck(w, n);
            }
        } else {
            w.resource_mut::<Session>().difficulty = diff;
        }
    });
    if replay.is_none()
        && let Some(path) = scores
    {
        app.world_mut().insert_resource(HighScores::load(path));
    }
    app.set_recording_meta("game", "deepcore");
    app.set_recording_meta("seed", seed.to_string());
    if let Some(n) = deck {
        app.set_recording_meta("deck", n.to_string());
    }
    app.set_recording_meta("arena", if arena { "1" } else { "0" });
    app.set_recording_meta("difficulty", diff.name());
    app.run()
}
