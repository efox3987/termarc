//! Cavefall on the terminal.
//! Usage: `cavefall [--gpu] [--lighting | --no-lighting] [--seed N] [--scores FILE] [--mute] [--volume 0-100] [--record FILE | --replay FILE [--speed X]]`.
//! Sound plays on the default device (silently without one, or with `--mute` or
//! `TERMARC_AUDIO=off`).
//! High scores live in `$XDG_DATA_HOME/cavefall/scores` (or `~/.local/share/...`) unless
//! `--scores` says otherwise; replays never touch them.

use termarc::prelude::*;

fn main() -> termarc::Result<()> {
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_secs());
    let mut seed_given = false;
    let (mut record, mut replay, mut speed) = (None::<String>, None::<String>, 1.0f32);
    let mut scores = cavefall::progress::HighScores::default_path();
    let mut gpu = false;
    let mut lighting = None;
    let mut mute = false;
    let mut volume = 80u32;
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
            "--scores" => scores = Some(need(args.next(), "--scores")?.into()),
            "--record" => record = Some(need(args.next(), "--record")?),
            "--replay" => replay = Some(need(args.next(), "--replay")?),
            "--speed" => {
                speed = need(args.next(), "--speed")?
                    .parse()
                    .map_err(|_| termarc::Error::config("--speed needs a number"))?;
            }
            "--gpu" => gpu = true,
            "--mute" => mute = true,
            "--volume" => {
                volume = need(args.next(), "--volume")?
                    .parse::<u32>()
                    .map_err(|_| termarc::Error::config("--volume needs a number 0-100"))?
                    .min(100);
            }
            "--lighting" => lighting = Some(true),
            "--no-lighting" => lighting = Some(false),
            "-h" | "--help" => {
                println!(
                    "cavefall [--gpu] [--lighting | --no-lighting] [--seed N] [--scores FILE] [--mute] [--volume 0-100] [--record FILE | --replay FILE [--speed X]]"
                );
                return Ok(());
            }
            other => return Err(termarc::Error::config(format!("unknown argument {other}"))),
        }
    }
    let mut base = if gpu {
        App::new().with_backend(GpuBackend::with_options(GpuOptions {
            title: "Cavefall".into(),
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
    let mut app = cavefall::configure(base.with_plugin(termarc::audio::plugin(mute)), seed);
    app.world_mut()
        .insert_resource(cavefall::audio::SoundSettings {
            volume: volume as f32 / 100.0,
        });
    if let Some(on) = lighting {
        app.world_mut()
            .insert_resource(cavefall::lighting::Lighting(on));
    }
    if replay.is_none()
        && let Some(path) = scores
    {
        app.world_mut()
            .insert_resource(cavefall::progress::HighScores::load(path));
    }
    app.set_recording_meta("game", "cavefall");
    app.set_recording_meta("seed", seed.to_string());
    app.run()
}
